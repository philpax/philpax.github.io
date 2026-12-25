//! The posts of the blog and the updates: which there are.

use std::path::PathBuf;

use paxsite_content::{INDEX_FILENAME, Stream};
use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::{Declared, DocumentFile, metadata, published},
    files::Dates,
    inputs::{Dir, EntryKind, Settings, Stamp},
};

/// The posts of a stream, newest first. Without drafts, unless the site has them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Posts(pub Stream);

impl Query for Posts {
    type Output = Vec<DocumentFile>;
    const LEVEL: Level = Level::above(&[Declared::LEVEL, Dates::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let drafts = cx.input(Settings).is_some_and(|settings| settings.drafts);
        let mut files = Vec::new();
        for folder in post_folders(&cx, self.0) {
            let index = folder.join(INDEX_FILENAME);
            if cx.input(Stamp(index.clone())).is_some() {
                files.extend(DocumentFile::at(&index));
            }
        }
        let declared = cx.all(files.iter().cloned().map(Declared)).await;
        let paths = files.iter().map(|file| Dates(file.path().to_path_buf()));
        let dates = cx.all(paths).await;

        let mut posts = Vec::new();
        for (file, (declared, dates)) in files.into_iter().zip(declared.iter().zip(dates)) {
            let is_draft = metadata(declared).is_some_and(|metadata| metadata.draft);
            if drafts || !is_draft {
                posts.push((published(declared, &dates), file));
            }
        }
        posts.sort_by(|(a_date, a), (b_date, b)| {
            (b_date.cmp(a_date)).then_with(|| a.location().id.cmp(&b.location().id))
        });
        posts.into_iter().map(|(_, file)| file).collect()
    }
}

/// The folders that should each hold a post of the stream.
pub fn post_folders<Q: Query>(cx: &Cx<Q>, stream: Stream) -> Vec<PathBuf> {
    let directory = stream.content_dir();
    let entries = cx.input(Dir(directory.clone())).unwrap_or_default();
    entries
        .iter()
        .filter(|(_, kind)| **kind == EntryKind::Directory)
        .map(|(name, _)| directory.join(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::{TestSite, post, settings};

    #[tokio::test(flavor = "multi_thread")]
    async fn posts_are_newest_first_and_leave_out_drafts() {
        let site = TestSite::of(&[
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
        let slugs = async |site: &TestSite| -> Vec<String> {
            let posts = site.get(Posts(Stream::Blog)).await;
            posts
                .iter()
                .map(|post| post.location().id.concat())
                .collect()
        };
        let all = ["undated", "broken", "draft", "new", "a", "b"];
        assert_eq!(slugs(&site).await, all);
        site.engine()
            .edit(|edit| edit.set(Settings, settings(false)));
        let without_drafts = ["undated", "broken", "new", "a", "b"];
        assert_eq!(slugs(&site).await, without_drafts);
    }
}
