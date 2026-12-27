//! Looks up what the Markdown on a page refers to: other documents, images, Bluesky posts, the
//! music library, and code to highlight.

use paxsite_content::{DocumentFile, link_target, linked_file};
use paxsite_engine::{Cx, query};

use super::{embeds::bluesky_post, music::music, previews::needs_preview};
use crate::{
    markdown::{Code, Highlighted, Needs, Resolved},
    route::Route,
    syntax::highlighter,
    views::data::Gathered,
};

/// Highlights a piece of code. Most of the time a page takes goes into this, so each piece is
/// done on its own, and only once.
#[query]
pub async fn highlight(_cx: &Cx, code: Code) -> Highlighted {
    highlighter().highlight(&code.grammar, &code.source)
}

pub async fn resolve(cx: &Cx, gathered: &impl Gathered) -> Resolved {
    let mut needs = Needs::default();
    gathered.add_needs(&mut needs);
    let mut resolved = Resolved::default();

    let (mut links, mut documents) = (Vec::new(), Vec::new());
    for link in needs.links {
        match DocumentFile::at(&linked_file(&link)) {
            Some(document) => {
                links.push(link);
                documents.push(link_target(document));
            }
            None => resolved.links.insert(link, None),
        }
    }
    let targets = cx.all(documents).await;
    for (link, target) in links.into_iter().zip(targets) {
        let url = target.as_ref().as_ref().map(|page| {
            let fragment = link.url.split_once('#').map(|(_, fragment)| fragment);
            let fragment = fragment.map(|fragment| format!("#{fragment}"));
            Route::from(page).url() + &fragment.unwrap_or_default()
        });
        resolved.links.insert(link, url);
    }

    let images: Vec<_> = needs.images.into_iter().collect();
    let previews = images.iter().map(|image| needs_preview(linked_file(image)));
    let previews = cx.all(previews).await;
    for (image, has_preview) in images.into_iter().zip(previews) {
        resolved.previews.insert(image, *has_preview);
    }

    let embeds: Vec<_> = needs.embeds.into_iter().collect();
    let posts = cx.all(embeds.iter().cloned().map(bluesky_post));
    for (embed, post) in embeds.iter().zip(posts.await) {
        resolved.embeds.insert(embed.clone(), post);
    }

    let code: Vec<_> = needs.code.into_iter().collect();
    let highlighted = cx.all(code.iter().cloned().map(highlight));
    for (code, html) in code.iter().zip(highlighted.await) {
        resolved.insert_code(code.clone(), html);
    }

    if needs.music_library {
        resolved.music_library = Some(cx.get(music()).await.as_ref().clone());
    }
    resolved
}
