//! The smaller versions of large images that documents show in their place.

use std::path::PathBuf;

use paxsite_content::{DocumentFile, catalogue, listing};
use paxsite_engine::{Cx, files::sources, query};
use paxsite_images::{
    image_size,
    previews::{self, Preview, PreviewFile},
};

use super::{
    attachments::files_beside,
    outputs::{File, Output},
    route::Route,
};

/// Whether an image is large and beside a document, and so has previews.
#[query]
pub async fn needs_preview(cx: &Cx, image: PathBuf) -> bool {
    let Some(directory) = image.parent() else {
        return false;
    };
    let beside = cx.get(listing(directory)).await;
    let has_document =
        (beside.keys()).any(|name| DocumentFile::at(&directory.join(name)).is_some());
    let is_large = |size| previews::needs_preview(&image, size);
    has_document && cx.get(image_size(&image)).await.is_some_and(is_large)
}

/// The smaller versions of large images.
#[query]
pub async fn previews(cx: &Cx) -> Vec<File> {
    let mut images = Vec::new();
    for document in &cx.get(catalogue()).await.in_sections {
        let page = Route::from(document).output();
        let files = files_beside(cx, document).await.into_iter();
        images.extend(files.map(|image| (page.clone(), image)));
    }
    let needed = images.iter().map(|(_, image)| needs_preview(image));
    let mut needed = cx.all(needed).await.into_iter();
    images.retain(|_| *needed.next().expect("one answer for each image"));

    let sources = sources(cx, images.iter().map(|(_, image)| image.clone())).await;
    let mut previews = Vec::new();
    for ((page, _), image) in images.into_iter().zip(sources) {
        for PreviewFile { name, preview } in Preview::both(&image) {
            let preview = Output::made(preview);
            previews.push(File::new(page.beside(name), preview, Some(&image.path)));
        }
    }
    previews
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, path::Path};

    use paxsite_engine::Disk as _;

    use super::*;
    use crate::site::{paths::OutputPath, tests::TestSite};

    #[tokio::test(flavor = "multi_thread")]
    async fn only_large_images_beside_documents_have_previews() {
        let site = TestSite::fixture();
        let wide = site
            .files()
            .disk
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
            let needed = site.get(needs_preview(path)).await;
            assert_eq!(needed, expected, "{path}");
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
        let previews = site.get(previews()).await.into_iter();
        let previews: BTreeMap<_, _> = previews.map(|file| (file.path, file.output)).collect();
        let paths: Vec<_> = previews.keys().map(ToString::to_string).collect();
        assert_eq!(
            paths,
            [
                "/notes/a/one/wide_preview.png",
                "/notes/a/one/wide_small.png",
                "/notes/a/two/wide_preview.png",
                "/notes/a/two/wide_small.png",
            ]
        );
        // Each is only made once.
        assert_eq!(
            previews[&OutputPath::at("/notes/a/one/wide_small.png")],
            previews[&OutputPath::at("/notes/a/two/wide_small.png")]
        );
    }
}
