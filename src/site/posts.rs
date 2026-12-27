use paxsite_content::{INDEX_FILENAME, Stream};
use paxsite_engine::{Cx, EntryKind, files, query};

use super::{
    context::settings,
    documents::{DocumentFile, declared, metadata, published},
    files::{dates, required_entries},
};
use crate::diagnostics::Diagnostic;

/// The posts of a stream, newest first. Without drafts, unless the site has them.
#[query]
pub async fn posts(cx: &Cx, stream: Stream) -> Vec<DocumentFile> {
    let directory = stream.content_dir();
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
    let all_dates = cx
        .all(documents.iter().map(|post| dates(post.path())))
        .await;
    let mut posts = Vec::new();
    for ((post, declared), dates) in documents.into_iter().zip(all_declared).zip(all_dates) {
        let metadata = metadata(&declared);
        if metadata.is_some_and(|metadata| metadata.draft) && !settings(cx).drafts {
            continue;
        }
        if metadata.is_some_and(|metadata| metadata.datetime.is_none()) {
            // Meanwhile it is shown with the date of its file.
            let error = "no datetime in the frontmatter";
            cx.report(Diagnostic::error(post.path(), error));
        }
        posts.push((published(&declared, &dates), post));
    }
    posts.sort_by(|(a_date, a), (b_date, b)| {
        (b_date.cmp(a_date)).then_with(|| a.location().id.cmp(&b.location().id))
    });
    posts.into_iter().map(|(_, post)| post).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::tests::{TestSite, post};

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
            let posts = site.get(posts(Stream::Blog)).await;
            posts
                .iter()
                .map(|post| post.location().id.concat())
                .collect()
        };
        let all = ["undated", "broken", "draft", "new", "a", "b"];
        assert_eq!(slugs(&site).await, all);
        let without_drafts = ["undated", "broken", "new", "a", "b"];
        assert_eq!(slugs(&site.without_drafts()).await, without_drafts);
    }
}
