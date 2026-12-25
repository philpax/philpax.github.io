//! The smaller versions of large images that documents show in their place.

use std::path::PathBuf;

use paxsite_engine::{Cx, Level, Query};

use super::{
    attachments::{directory_of, files_beside},
    catalogue::Catalogue,
    documents::DocumentFile,
    files::{ImageSize, SOURCES_LEVEL, sources},
    inputs::Dir,
    outputs::{Output, Part, Rank},
};
use crate::previews::{self, Preview};

/// Whether an image has smaller versions of itself: it is large, and beside a document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NeedsPreview(pub PathBuf);

impl Query for NeedsPreview {
    type Output = bool;
    const LEVEL: Level = Level::above(&[ImageSize::LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let Some(directory) = self.0.parent() else {
            return false;
        };
        let beside = cx.input(Dir(directory.to_path_buf())).unwrap_or_default();
        let has_document =
            (beside.keys()).any(|name| DocumentFile::at(&directory.join(name)).is_some());
        has_document
            && cx
                .get(ImageSize(self.0.clone()))
                .await
                .is_some_and(|size| previews::needs_preview(&self.0, size))
    }
}

/// The previews of every large image, beside it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Previews;

impl Query for Previews {
    type Output = Part;
    const LEVEL: Level = Level::above(&[Catalogue::LEVEL, NeedsPreview::LEVEL, SOURCES_LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut images = Vec::new();
        for document in &cx.get(Catalogue).await.in_sections {
            let directory = directory_of(document);
            let files = files_beside(&cx, document).into_iter();
            images.extend(files.map(|image| (directory.clone(), image)));
        }
        let needed = images.iter().map(|(_, image)| NeedsPreview(image.clone()));
        let mut needed = cx.all(needed).await.into_iter();
        images.retain(|_| *needed.next().expect("one answer for each image"));

        let paths = images.iter().map(|(_, image)| image.clone()).collect();
        let mut previews = Part::default();
        for ((directory, _), image) in images.into_iter().zip(sources(&cx, paths).await) {
            for (name, preview) in Preview::both(&image) {
                let (path, preview) = (directory.join(name), Output::made(preview));
                previews.add(path, Rank::Document, preview, Some(&image.path));
            }
        }
        previews
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, path::Path};

    use super::*;
    use crate::site::{Io as _, testing::TestSite};

    #[tokio::test(flavor = "multi_thread")]
    async fn only_large_images_beside_documents_have_previews() {
        let site = TestSite::fixture();
        let wide = site
            .io()
            .read(Path::new("content/blog/first-post/wide.png"))
            .unwrap();
        site.save("content/blog/first-post/nested/wide.png", wide);
        for (path, expected) in [
            ("content/blog/first-post/wide.png", true),
            ("content/blog/first-post/small.png", false),
            ("content/blog/first-post/clip.mp4", false),
            ("content/blog/first-post/gone.png", false),
            // Not served, so its previews would not be either.
            ("content/blog/first-post/nested/wide.png", false),
        ] {
            assert_eq!(
                site.get(NeedsPreview(path.into())).await,
                expected,
                "{path}"
            );
        }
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
        let previews: BTreeMap<_, _> = previews.outputs().collect();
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
            previews[&PathBuf::from("notes/a/one/wide_small.png")],
            previews[&PathBuf::from("notes/a/two/wide_small.png")]
        );
    }
}
