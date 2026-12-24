//! After any changes to a site, everything about it is as if it had been read for the first time.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use paxsite_engine::artifact_hash;

use super::{
    FileHashes, FontCut, HashIndex, Output, Outputs, Script, Settings, SiteReport, Stylesheet,
    WantedFonts,
    files::{FileHash, KnownFiles},
    outputs::Artifact,
    testing::{TestSite, settings},
};

/// Makes 60 random changes for each of several seeds, 960 in all, and compares every output with
/// a new engine's after each. Run it after a change to a query or to the engine. To try more, set
/// `PAXSITE_SITE_SEEDS` to how many:
///
/// ```sh
/// cargo test --release -- --ignored incremental_matches_clean
/// ```
#[test]
#[ignore = "slow, and only a change to the graph can break it"]
fn incremental_matches_clean() {
    let seeds = std::env::var("PAXSITE_SITE_SEEDS").map_or(16, |seeds| seeds.parse().unwrap());
    let threads = std::thread::available_parallelism().map_or(4, usize::from) as u64;
    for first in (1..=seeds).step_by(threads as usize) {
        std::thread::scope(|scope| {
            for seed in first..(first + threads).min(seeds + 1) {
                scope.spawn(move || {
                    let runtime = tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(4)
                        .enable_all()
                        .build();
                    runtime.unwrap().block_on(change_at_random(seed, 60));
                });
            }
        });
    }
}

async fn change_at_random(seed: u64, changes: usize) {
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let site = TestSite::fixture();
    let original = site.io().files();
    let mut drafts = true;
    let mut remembered = KnownFiles::default();
    let mut log = Vec::new();
    for change in 0..changes {
        // Several at once now and then, and sometimes with work from the last one under way.
        let mut paths = Vec::new();
        for _ in 0..[1, 1, 1, 3][random.below(4)] {
            let change = random_change(&site, &original, &mut random);
            log.push(change.0);
            paths.extend(change.1);
        }
        site.rescan(paths);
        if random.below(8) == 0 {
            log.push("commit".to_string());
            site.io().commit(change as i64);
            site.rescan_head();
        }
        if random.below(16) == 0 {
            drafts = !drafts;
            log.push(format!("drafts: {drafts}"));
            site.engine()
                .edit(|edit| edit.set(Settings, settings(drafts)));
        }
        if random.below(4) == 0 {
            log.push("(not looked at)".to_string());
            let looking = everything(&site);
            let _ = tokio::time::timeout(std::time::Duration::from_millis(3), looking).await;
            continue;
        }

        let clean = TestSite::with(Arc::clone(site.io()), settings(drafts));
        // What an earlier run remembered of the files, which have changed since.
        (clean.engine()).edit(|edit| edit.set(HashIndex, remembered.clone()));
        if random.below(4) == 0 {
            remembered = site.get(FileHashes).await;
        }
        let (now, clean) = (everything(&site).await, everything(&clean).await);
        let differ = |path: &&String| now.get(*path) != clean.get(*path);
        let mut paths: Vec<_> = now.keys().chain(clean.keys()).filter(differ).collect();
        paths.sort();
        paths.dedup();
        assert!(
            paths.is_empty(),
            "seed {seed} differs in {paths:?} after:\n{}",
            log.join("\n")
        );
    }
}

/// Every output, by its path, with what is wrong with the site.
async fn everything(site: &TestSite) -> BTreeMap<String, String> {
    let fonts = site.get(WantedFonts).await;
    site.engine().edit(|edit| edit.set(FontCut, fonts));
    let mut all = BTreeMap::from([(
        "(report)".to_string(),
        format!("{:?}", site.get(SiteReport).await),
    )]);
    for (path, output) in site.get(Outputs).await {
        let contents = match output {
            Output::Page(page) => format!("{:?}", site.get(page).await),
            #[cfg(feature = "dump_tree")]
            Output::Tree(page) => format!("{:?}", site.get(page).await.tree),
            Output::Feed(feed) => format!("{:?}", site.get(feed).await),
            Output::Stylesheet => format!("{:?}", site.get(Stylesheet).await),
            Output::Script => format!("{:?}", site.get(Script).await),
            Output::Text(text) => text,
            Output::File(path) => format!("{path:?} {:?}", site.get(FileHash(path.clone())).await),
            Output::Artifact(artifact) => match artifact {
                Artifact::Font(make) => artifact_hash(&make),
                Artifact::Preview(make) => artifact_hash(&make),
                Artifact::Og(make) => artifact_hash(&make),
                Artifact::Icon(make) => artifact_hash(&make),
                Artifact::Garden(make) => artifact_hash(&make),
            }
            .unwrap(),
        };
        all.insert(path.display().to_string(), contents);
    }
    all
}

type Files = BTreeMap<PathBuf, Arc<[u8]>>;

/// Changes the files. Gives what it did, and the paths to report.
fn random_change(site: &TestSite, original: &Files, random: &mut Random) -> (String, Vec<PathBuf>) {
    let io = site.io();
    // These are large, and only copied or hashed. They have a kind of change to themselves.
    let is_dull = |path: &PathBuf| {
        path.starts_with("assets/source/fonts") || path.starts_with("assets/source/eglantine")
    };
    let mut files = io.files();
    let dull: Vec<_> = files.keys().filter(|path| is_dull(path)).cloned().collect();
    files.retain(|path, _| !is_dull(path));
    let missing: Vec<_> = (original.iter())
        .filter(|(path, contents)| !is_dull(path) && files.get(*path) != Some(*contents))
        .collect();
    let paths: Vec<_> = files.keys().cloned().collect();
    let documents: Vec<_> = (paths.iter())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .collect();
    let path = paths[random.below(paths.len())].clone();
    let contents = &files[&path];

    match random.below(16) {
        // Back to how it was, so that the site doesn't only fall apart.
        0..=2 if !missing.is_empty() => {
            let (path, contents) = missing[random.below(missing.len())];
            io.write(path, contents);
            (format!("restore {path:?}"), vec![path.clone()])
        }
        3 => {
            io.remove(&path);
            (format!("remove {path:?}"), vec![path])
        }
        4 => {
            let directory = path.parent().unwrap().to_path_buf();
            let inside = files.keys().filter(|path| path.starts_with(&directory));
            let mut reported: Vec<_> = inside.cloned().collect();
            if directory.iter().count() < 3 {
                return ("nothing".to_string(), vec![]);
            }
            io.remove_all(&directory);
            reported.push(directory.clone());
            (format!("remove everything in {directory:?}"), reported)
        }
        5 => {
            let name = ["Engine.md", "New.md", "index.md", "hero.jpg"][random.below(4)];
            let new = paths[random.below(paths.len())].with_file_name(name);
            io.write(&new, contents);
            if random.below(2) == 0 {
                return (format!("copy {path:?} to {new:?}"), vec![new]);
            }
            io.remove(&path);
            (format!("move {path:?} to {new:?}"), vec![path, new])
        }
        6 => {
            let other = &paths[random.below(paths.len())];
            io.write(&path, &files[other]);
            (format!("write {other:?} over {path:?}"), vec![path])
        }
        7 => {
            let half = &contents[..contents.len() / 2];
            io.write(&path, half);
            (format!("cut {path:?} in half"), vec![path])
        }
        8 => {
            let locked = io.locked();
            let (directory, lock) = match locked.first() {
                Some(directory) if random.below(3) > 0 => (directory.clone(), false),
                _ => (path.parent().unwrap().to_path_buf(), true),
            };
            io.lock(&directory, lock);
            // Sometimes all that is heard of is a file in it.
            let mut inside = paths.iter().filter(|path| path.starts_with(&directory));
            let reported = match random.below(2) {
                0 => inside.next().unwrap_or(&directory).clone(),
                _ => directory.clone(),
            };
            let change = format!("lock {directory:?}: {lock}, seen at {reported:?}");
            (change, vec![reported])
        }
        9 => (format!("report {path:?} for nothing"), vec![path]),
        10 => {
            let path = dull[random.below(dull.len())].clone();
            let original = &original[&path];
            match io.files()[&path] == *original {
                true => io.write(&path, [original, &b"\n"[..]].concat()),
                false => io.write(&path, original),
            }
            (format!("change or restore {path:?}"), vec![path])
        }
        _ if !documents.is_empty() => {
            let path = documents[random.below(documents.len())].clone();
            let Ok(text) = String::from_utf8(files[&path].to_vec()) else {
                return ("nothing".to_string(), vec![]);
            };
            let (from, to) = EDITS[random.below(EDITS.len())];
            let edited = match from {
                "" => text + to,
                from => text.replacen(from, to, 1),
            };
            io.write(&path, edited);
            (format!("in {path:?}, {from:?} to {to:?}"), vec![path])
        }
        _ => ("nothing".to_string(), vec![]),
    }
}

/// Changes to a document: what to replace, or nothing to add to its end.
const EDITS: &[(&str, &str)] = &[
    ("", "\n\nMore text, with ẞ.\n"),
    (
        "",
        "\n\n# A heading\n\n[to it](#a-heading) and [away](#gone)\n",
    ),
    (
        "",
        "\n\n[a note](../Projects/Engine.md) and [a post](../../blog/second-post/index.md)\n",
    ),
    ("", "\n\n<MusicLibrary />\n"),
    (
        "",
        "\n\n![An image](small.png)\n\n```rust\nlet a = 1;\n```\n",
    ),
    (
        "",
        "\n\n![Another's](../../blog/first-post/wide.png)\n\n\
         [and a link to it](../../blog/first-post/wide.png)\n",
    ),
    (
        "",
        "\n\n<BlueskyPost post=\"https://bsky.app/profile/example.test/post/3abcxyz\" />\n",
    ),
    ("<!-- more -->", ""),
    ("title = \"", "title = \"Not "),
    ("datetime = 2025-01-01", "datetime = 2025-03-01"),
    ("tags = [", "tags = [\"music\", "),
    ("tags = [\"building\"", "tags = [\"unheard-of\""),
    ("+++\n", "+++\ndraft = true\n"),
    ("+++\n", "+++\nnonsense\n"),
    ("+++", "#REDIRECT=Engine.md\n+++"),
    ("a", "e"),
    ("# ", "## "),
    ("](", "](../"),
];

struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }
}
