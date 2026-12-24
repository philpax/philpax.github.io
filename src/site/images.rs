//! The images that are made for the site.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use paxsite_content::{DocumentType, Location};
use paxsite_engine::{Cx, Level, Query};

use super::{
    documents::files_beside,
    files::{SOURCES_LEVEL, sources},
    links::NeedsPreview,
    listings::DocumentPaths,
};
use crate::{
    icon::{self, Icon},
    previews::Preview,
};

/// The previews of every large image, by the path of the file from the root of the output.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Previews;

impl Query for Previews {
    type Output = BTreeMap<PathBuf, Preview>;
    const LEVEL: Level = Level::above(&[DocumentPaths::LEVEL, NeedsPreview::LEVEL, SOURCES_LEVEL]);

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
        let needed = cx.all(needed).await;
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
    const LEVEL: Level = Level::above(&[SOURCES_LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let source = sources(&cx, vec![icon::SOURCE.into()]).await.remove(0);
        Icon::all(&source).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::testing::TestSite;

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
