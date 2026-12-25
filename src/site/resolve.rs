//! Looks up what the Markdown on a page refers to: other documents, images, Bluesky posts, the
//! music library, and code to highlight.

use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::DocumentFile,
    embeds::BlueskyPost,
    links::{LinkTarget, linked_file},
    music::Music,
    previews::NeedsPreview,
};
use crate::{
    markdown::{Code, Highlighted, Needs, Resolved},
    syntax::highlighter,
    views::data::Gathered,
};

/// Highlights a piece of code. Most of the time a page takes goes into this, so each piece is
/// done on its own, and only once.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Highlight(pub Code);

impl Query for Highlight {
    type Output = Highlighted;

    async fn run(self, _cx: Cx<Self>) -> Self::Output {
        highlighter().highlight(&self.0.grammar, &self.0.source)
    }
}

/// What [`resolve`] reads, for the queries that call it.
pub const RESOLVE_LEVEL: Level = Level::above(&[
    LinkTarget::LEVEL,
    NeedsPreview::LEVEL,
    BlueskyPost::LEVEL,
    Highlight::LEVEL,
    Music::LEVEL,
]);

/// Looks up everything that the Markdown in `gathered` refers to.
pub async fn resolve<Q: Query>(cx: &Cx<Q>, gathered: &impl Gathered) -> Resolved {
    let mut needs = Needs::default();
    gathered.add_needs(&mut needs);
    let mut resolved = Resolved::default();

    let (mut links, mut documents) = (Vec::new(), Vec::new());
    for link in needs.links {
        match DocumentFile::at(&linked_file(&link)) {
            Some(document) => {
                links.push(link);
                documents.push(LinkTarget(document));
            }
            None => resolved.links.insert(link, None),
        }
    }
    let targets = cx.all(documents).await;
    for (link, target) in links.into_iter().zip(targets) {
        let url = target.as_ref().as_ref().map(|page| {
            let fragment = link.url.split_once('#').map(|(_, fragment)| fragment);
            let fragment = fragment.map(|fragment| format!("#{fragment}"));
            page.url() + &fragment.unwrap_or_default()
        });
        resolved.links.insert(link, url);
    }

    let images: Vec<_> = needs.images.into_iter().collect();
    let previews = images.iter().map(|image| NeedsPreview(linked_file(image)));
    let previews = cx.all(previews).await;
    for (image, has_preview) in images.into_iter().zip(previews) {
        resolved.previews.insert(image, *has_preview);
    }

    let embeds: Vec<_> = needs.embeds.into_iter().collect();
    let posts = cx.all(embeds.iter().cloned().map(BlueskyPost));
    for (embed, post) in embeds.iter().zip(posts.await) {
        resolved.embeds.insert(embed.clone(), post);
    }

    let code: Vec<_> = needs.code.into_iter().collect();
    let highlighted = cx.all(code.iter().cloned().map(Highlight));
    for (code, html) in code.iter().zip(highlighted.await) {
        resolved.insert_code(code.clone(), html);
    }

    if needs.music_library {
        resolved.music_library = Some(cx.get(Music).await.as_ref().clone().ok());
    }
    resolved
}
