//! The images that are made for the site.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use paxsite_content::{DocumentType, HERO_IMAGE, Location, credits_path};
use paxsite_engine::{Cx, Query};

use super::{
    Dir,
    documents::files_beside,
    files::{Dates, Text, sources},
    level,
    links::NeedsPreview,
    listings::{DocumentPaths, TagIndex},
    summaries::{DocumentSummary, TagsFile},
};
use crate::{
    icon::{self, Icon},
    og_image::{self, Card, Og, Style},
    previews::Preview,
    styles,
};

/// The previews of every large image, by the path of the file from the root of the output.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Previews;

impl Query for Previews {
    type Output = BTreeMap<PathBuf, Preview>;
    const LEVEL: u32 = level::LIST + 1;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut images = Vec::new();
        for path in cx.get(DocumentPaths).await.iter() {
            let location = Location::of(path).expect("each is a document");
            if location.document_type != DocumentType::Page {
                let directory = location.route_path().dir_path(Path::new(""));
                let files = files_beside(&cx, path).into_iter();
                images.extend(files.map(|image| (directory.clone(), image)));
            }
        }
        let needed = images.iter().map(|(_, image)| NeedsPreview(image.clone()));
        let needed = cx.all(needed.collect()).await;
        let mut needed = needed.into_iter();
        images.retain(|_| *needed.next().expect("one answer for each image"));

        let paths = images.iter().map(|(_, image)| image.clone()).collect();
        images
            .into_iter()
            .zip(sources(&cx, paths).await)
            .flat_map(|((directory, _), image)| {
                Preview::both(&image).map(|(name, preview)| (directory.join(name), preview))
            })
            .collect()
    }
}

/// The site's icons, by the path of the file from the root of the output.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Icons;

impl Query for Icons {
    type Output = BTreeMap<PathBuf, Icon>;
    const LEVEL: u32 = level::FILE + 1;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let source = sources(&cx, vec![icon::SOURCE.into()]).await.remove(0);
        Icon::all(&source).into()
    }
}

/// The images that stand for pages where they are shared, by the path of the file from the
/// root of the output.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OgImages;

impl Query for OgImages {
    type Output = BTreeMap<PathBuf, Og>;
    const LEVEL: u32 = level::LIST + 2;

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut cards = Vec::new();

        let paths = cx.get(DocumentPaths).await;
        let paths = paths.iter().filter(|path| {
            Location::of(path).is_some_and(|at| at.document_type != DocumentType::Page)
        });
        let summaries = cx.all(paths.cloned().map(DocumentSummary).collect()).await;
        for summary in &summaries {
            let directory = summary.source_path.parent().unwrap_or(Path::new(""));
            let beside = cx.input(Dir(directory.to_path_buf())).unwrap_or_default();
            let hero = match beside.contains_key(HERO_IMAGE) {
                true => sources(&cx, vec![directory.join(HERO_IMAGE)]).await.pop(),
                false => None,
            };
            let last_modified = match summary.last_modified {
                Some(last_modified) => last_modified,
                None => cx.get(Dates(summary.source_path.clone())).await.last_commit,
            };
            let card = Card::document(summary, Some(last_modified), hero);
            cards.push((summary.location.og_image_path(), card));
        }

        let credits = cx.get(DocumentSummary(credits_path())).await;
        for (name, card) in Card::pages(&credits.title) {
            cards.push((og_image::page_image_path(name), card));
        }

        let tags = cx.get(TagsFile).await;
        for tag in cx.get(TagIndex).await.keys() {
            let description = tags.config.descriptions.get(tag);
            let card = Card::tag(tag, description.map(String::as_str));
            cards.push((og_image::tag_image_path(tag), card));
        }

        let tokens = cx.get(Text(styles::tokens_path())).await;
        let style = Arc::new(Style {
            author: paxsite_content::CONFIG.author.to_string(),
            // Without them, the stylesheet is an error, and so is drawing any of these.
            tokens: tokens.as_ref().clone().unwrap_or_default(),
            icon: sources(&cx, vec![icon::SOURCE.into()]).await.remove(0),
            fonts: sources(&cx, og_image::font_paths()).await,
        });
        cards
            .into_iter()
            .map(|(url, card)| {
                let path = url.trim_start_matches('/').into();
                (path, Og::new(&url, card, Arc::clone(&style)))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::TestSite;

    #[tokio::test(flavor = "multi_thread")]
    async fn only_images_that_show_something_new_are_drawn_again() {
        const POST: &str = "content/blog/first-post/index.md";
        let site = TestSite::fixture();
        let changed = async |change: &dyn Fn()| -> Vec<String> {
            let before = site.get(OgImages).await;
            change();
            let after = site.get(OgImages).await;
            assert!(before.keys().eq(after.keys()));
            let changed = after.into_iter().filter(|(path, og)| before[path] != *og);
            changed
                .map(|(path, _)| path.display().to_string())
                .collect()
        };
        let text = site.io().text(POST);
        let edited = text.clone() + "\n\nMore.\n";
        assert_eq!(changed(&|| site.save(POST, &edited)).await, [""; 0]);
        let retitled = text.replacen("The first post", "The very first post", 1);
        assert_eq!(
            changed(&|| site.save(POST, &retitled)).await,
            ["og-images/blog/first-post.png"]
        );
        let all = site.get(OgImages).await.len();
        assert_eq!(
            changed(&|| site.save(icon::SOURCE, "another")).await.len(),
            all
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn each_note_of_a_folder_has_the_previews_of_its_images() {
        let site = TestSite::of(&[
            ("content/notes/A/One.md", ""),
            ("content/notes/A/Two.md", ""),
        ]);
        let mut wide = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_luma8(1600, 1)
            .write_to(&mut wide, image::ImageFormat::Png)
            .unwrap();
        site.save("content/notes/A/wide.png", wide.get_ref());
        let previews = site.get(Previews).await;
        let paths: Vec<_> = previews.keys().map(|path| path.to_str().unwrap()).collect();
        assert_eq!(
            paths,
            [
                "notes/a/one/wide_preview.png",
                "notes/a/one/wide_small.png",
                "notes/a/two/wide_preview.png",
                "notes/a/two/wide_small.png",
            ]
        );
        // Each is only made once.
        assert_eq!(
            previews[Path::new("notes/a/one/wide_small.png")],
            previews[Path::new("notes/a/two/wide_small.png")]
        );
    }
}
