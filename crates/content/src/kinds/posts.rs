//! A section of dated posts, each in a folder of its own.

use std::path::{Path, PathBuf};

use paxsite_engine::{Cx, Diagnostic, EntryKind, files, query};

use crate::{
    CONTENT_DIR, DocumentFile, INDEX_FILENAME, Location, SectionId,
    context::settings,
    directories::required_entries,
    documents::{declared, metadata, published},
    repository::dates,
    slugify,
};

/// The posts of a section, newest first. Without drafts, unless the site has them.
#[query]
pub async fn posts(cx: &Cx, section: SectionId) -> Vec<DocumentFile> {
    let directory = directory(section);
    let entries = required_entries(cx, directory.clone()).await;
    let folders = entries
        .iter()
        .filter(|(_, kind)| **kind == EntryKind::Directory);
    let folders: Vec<_> = folders.map(|(name, _)| directory.join(name)).collect();
    let indexes = folders.iter().map(|folder| folder.join(INDEX_FILENAME));
    let exist = cx.all(indexes.clone().map(files::exists)).await;
    let mut documents = Vec::new();
    for ((folder, index), exists) in folders.iter().zip(indexes).zip(exist) {
        match *exists {
            true => documents.extend(DocumentFile::at(&index)),
            false => {
                let error = format!("there is no {INDEX_FILENAME} in it");
                cx.report(Diagnostic::error(folder, error));
            }
        }
    }

    let all_declared = cx.all(documents.iter().map(declared)).await;
    let mut posts = Vec::new();
    for (post, declared) in documents.into_iter().zip(all_declared) {
        let metadata = metadata(&declared);
        if metadata.is_some_and(|metadata| metadata.draft) && !settings(cx).drafts {
            continue;
        }
        if metadata.is_some_and(|metadata| metadata.datetime.is_none()) {
            // Meanwhile it is shown with the date of its file.
            let error = "no datetime in the frontmatter";
            cx.report(Diagnostic::error(post.path(), error));
        }
        let datetime = match metadata.and_then(|metadata| metadata.datetime) {
            Some(datetime) => datetime,
            None => published(&declared, &*cx.get(dates(post.path())).await),
        };
        posts.push((datetime, post));
    }
    posts.sort_by(|(a_date, a), (b_date, b)| {
        (b_date.cmp(a_date)).then_with(|| a.location().id.cmp(&b.location().id))
    });
    posts.into_iter().map(|(_, post)| post).collect()
}

/// The file for a post with a title, from the site root. Fails if the title gives no address.
pub fn post_path(section: SectionId, title: &str) -> anyhow::Result<PathBuf> {
    let path = directory(section).join(slugify(title)).join(INDEX_FILENAME);
    anyhow::ensure!(
        Location::of(&path).is_some(),
        "a post can't be called {title:?}"
    );
    Ok(path)
}

pub(super) fn locate(section: SectionId, path: &Path) -> Option<Location> {
    let post = path.strip_prefix(directory(section)).ok()?;
    let (folder, file) = (post.parent()?, post.file_name()?);
    if file != INDEX_FILENAME || folder.components().count() != 1 {
        return None;
    }
    let slug = folder.to_string_lossy().into_owned();
    Some(Location {
        section: Some(section),
        id: vec![slug.clone()],
        display_path: vec![slug],
    })
}

// --- Private implementation details ---

/// From the site root.
fn directory(section: SectionId) -> PathBuf {
    Path::new(CONTENT_DIR).join(section.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{TestContent, post};

    #[tokio::test(flavor = "multi_thread")]
    async fn posts_are_newest_first_and_leave_out_drafts() {
        let content = TestContent::of(&[
            ("content/blog/b/index.md", &post("B", 1, "")),
            ("content/blog/a/index.md", &post("A", 1, "")),
            (
                "content/blog/draft/index.md",
                &post("Draft", 3, "draft = true"),
            ),
            ("content/blog/new/index.md", &post("New", 2, "")),
            ("content/blog/empty/image.png", ""),
            // Dated by their files, which are newer.
            ("content/blog/broken/index.md", "+++\nnonsense\n+++\n"),
            ("content/blog/undated/index.md", "+++\ntitle = \"U\"\n+++\n"),
        ]);
        let slugs = async |content: &TestContent| -> Vec<String> {
            let posts = content.get(posts(SectionId::named("blog"))).await;
            let slugs = posts.iter().map(|post| post.location().id.concat());
            slugs.collect()
        };
        let all = ["undated", "broken", "draft", "new", "a", "b"];
        assert_eq!(slugs(&content).await, all);
        let without_drafts = ["undated", "broken", "new", "a", "b"];
        assert_eq!(slugs(&content.without_drafts()).await, without_drafts);
    }

    #[test]
    fn a_post_is_called_something_that_gives_an_address() {
        let path = |title| post_path(SectionId::named("updates"), title);
        assert_eq!(
            path("It's new!").unwrap(),
            Path::new("content/updates/its-new/index.md")
        );
        assert!(path("???").is_err() && path("").is_err());
    }
}
