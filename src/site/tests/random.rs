//! Checks that after any changes to a site, its outputs are those of a site that is read anew.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

use paxsite_engine::{MemoryDisk, files::file_hash};
use paxsite_testing::TestDir;

use super::*;
use crate::site::{Fonts, Output, outputs, rendered_text};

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
    // A site like that of the server, and one like that of a build.
    let is_server = seed.is_multiple_of(2);
    let fonts = Fonts {
        are_whole: is_server,
    };
    let cache = TestDir::new("random");
    let files = Files::fixture(MemoryDisk::new(cache.path().into()));
    let site = TestSite::with(files, is_server, fonts);
    let original = site.files().disk.files();
    let mut log = Vec::new();
    for change in 0..changes {
        // Several at once now and then, and sometimes with work from the last one under way.
        let mut paths = Vec::new();
        for _ in 0..[1, 1, 1, 3][random.below(4)] {
            let change = random_change(&site, &original, &mut random);
            log.push(change.0);
            paths.extend(change.1);
        }
        site.engine().changed(paths);
        if random.below(8) == 0 {
            log.push("commit".to_string());
            site.commit(change as u64);
        }
        if random.below(4) == 0 {
            log.push("(not looked at)".to_string());
            let looking = everything(&site);
            let _ = tokio::time::timeout(std::time::Duration::from_millis(3), looking).await;
            continue;
        }

        // It also has what an earlier run knew of the files, which have changed since.
        let clean = TestSite::with(site.files().clone(), is_server, fonts);
        if random.below(4) == 0 {
            site.engine().save().unwrap();
        }
        let (now, clean) = (everything(&site).await, everything(&clean).await);
        let paths = now.keys().chain(clean.keys()).collect::<BTreeSet<_>>();
        for path in paths {
            let [now, clean] = [&now, &clean].map(|all| all.get(path).map_or("", String::as_str));
            // Only the first line that differs, since a page is long.
            let mut lines = now.lines().zip(clean.lines());
            let line = lines.find(|(now, clean)| now != clean);
            assert!(
                now == clean,
                "seed {seed} differs in {path:?}, at {line:?}, after:\n{}",
                log.join("\n")
            );
        }
    }
}

/// Every output, by its path, with what is wrong with the site.
async fn everything(site: &TestSite) -> BTreeMap<String, String> {
    let outputs = site.get(outputs()).await;
    let problems = report(site).await.join("\n");
    let mut all = BTreeMap::from([("(problems)".to_string(), problems)]);
    for (path, output) in outputs {
        let contents = match output {
            Output::Text(text) => format!("{:?}", site.get(rendered_text(text)).await),
            Output::File(path) => format!("{path:?} {:?}", site.get(file_hash(&path)).await),
            Output::Made(artifact) => artifact.hash().unwrap(),
        };
        all.insert(path.to_string(), contents);
    }
    all
}

type Contents = BTreeMap<PathBuf, Arc<[u8]>>;

/// Changes the files. Gives what it did, and the paths to report.
fn random_change(
    site: &TestSite,
    original: &Contents,
    random: &mut Random,
) -> (String, Vec<PathBuf>) {
    let disk = &site.files().disk;
    // These are large, and only copied or hashed. They have a kind of change to themselves.
    let is_dull = |path: &PathBuf| {
        path.starts_with("assets/source/fonts") || path.starts_with("assets/source/eglantine")
    };
    let mut files = disk.files();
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
            let new = disk.write(path, contents);
            (format!("restore {path:?}"), new)
        }
        3 => {
            let gone = disk.remove(&path);
            (format!("remove {path:?}"), gone)
        }
        4 => {
            let directory = path.parent().unwrap().to_path_buf();
            if directory.iter().count() < 3 {
                return ("nothing".to_string(), vec![]);
            }
            let gone = disk.remove(&directory);
            (format!("remove everything in {directory:?}"), gone)
        }
        5 => {
            let name = ["Engine.md", "New.md", "index.md", "hero.jpg"][random.below(4)];
            let new = paths[random.below(paths.len())].with_file_name(name);
            disk.write(&new, contents);
            if random.below(2) == 0 {
                return (format!("copy {path:?} to {new:?}"), vec![new]);
            }
            let mut changed = disk.remove(&path);
            let change = format!("move {path:?} to {new:?}");
            changed.push(new);
            (change, changed)
        }
        6 => {
            let other = &paths[random.below(paths.len())];
            disk.write(&path, &files[other]);
            (format!("write {other:?} over {path:?}"), vec![path])
        }
        7 => {
            let half = &contents[..contents.len() / 2];
            disk.write(&path, half);
            (format!("cut {path:?} in half"), vec![path])
        }
        8 => {
            let locked = disk.locked();
            let (directory, lock) = match locked.first() {
                Some(directory) if random.below(3) > 0 => (directory.clone(), false),
                _ => (path.parent().unwrap().to_path_buf(), true),
            };
            disk.lock(&directory, lock);
            (format!("lock {directory:?}: {lock}"), vec![directory])
        }
        9 => (format!("report {path:?} for nothing"), vec![path]),
        10 => {
            let path = dull[random.below(dull.len())].clone();
            let original = &original[&path];
            match disk.files()[&path] == *original {
                true => disk.write(&path, [original, &b"\n"[..]].concat()),
                false => disk.write(&path, original),
            };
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
            disk.write(&path, edited);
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
