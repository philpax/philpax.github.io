use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    thread::JoinHandle,
};

use anyhow::Context;
use rayon::prelude::*;

/// Images larger than this in either dimension get a resized preview.
const PREVIEW_MAX_DIMENSION: u32 = 1536;
/// Small preview width: 2x the widest CityPoster display width (~27rem).
const SMALL_PREVIEW_WIDTH: u32 = 864;

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

/// Whether an image of this width and height is large enough to have previews.
pub fn needs_preview((width, height): (u32, u32)) -> bool {
    width > PREVIEW_MAX_DIMENSION || height > PREVIEW_MAX_DIMENSION
}

/// The URL of an image's preview, for an image that has them.
pub fn preview_url(url: &str) -> String {
    suffixed_path(Path::new(url), "_preview")
        .to_string_lossy()
        .into_owned()
}

/// Like [`preview_url`], for the small preview: [`SMALL_PREVIEW_WIDTH`] wide, for layouts
/// like CityPoster.
pub fn small_preview_url(url: &str) -> String {
    suffixed_path(Path::new(url), "_small")
        .to_string_lossy()
        .into_owned()
}

/// Whether an image's URL is the path of a file, which may have previews.
pub fn is_local_image(url: &str) -> bool {
    is_image_path(Path::new(url)) && !url.contains("://") && !url.starts_with("//")
}

/// Returns whether the given path has an image extension.
fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_lowercase().as_str()))
}

/// Tracks which images need preview variants (because they exceed the size threshold).
#[derive(Debug)]
pub struct ImageStore {
    /// Source paths of images that need a resized preview.
    needs_preview: HashSet<PathBuf>,
}
impl ImageStore {
    /// Build the store by scanning all image files from the given content.
    pub fn new(content: &crate::content::Content) -> Self {
        let needs_preview: HashSet<PathBuf> = content
            .all_associated_files()
            .filter(|p| is_image_path(p))
            .filter(|path| {
                let Ok(reader) = image::ImageReader::open(path) else {
                    return false;
                };
                let Ok((w, h)) = reader.into_dimensions() else {
                    return false;
                };
                needs_preview((w, h))
            })
            .cloned()
            .collect();
        Self { needs_preview }
    }

    /// Returns `true` if this image needs a preview (is larger than the threshold).
    pub fn needs_preview(&self, source_path: &Path) -> bool {
        self.needs_preview.contains(source_path)
    }

    /// Spawn a background thread to generate preview images for all documents.
    /// Returns a join handle that resolves when all previews are generated.
    pub fn spawn_preview_generation(
        self: Arc<Self>,
        content: Arc<crate::content::Content>,
        output_dir: &Path,
    ) -> JoinHandle<anyhow::Result<()>> {
        let output_dir = output_dir.to_path_buf();

        std::thread::spawn(move || {
            use crate::content::{DocumentFolderNode, DocumentLeafNode, DocumentNode};

            let mut all_docs: Vec<&crate::content::Document> = Vec::new();
            all_docs.extend(&content.blog.documents);
            all_docs.extend(&content.updates.documents);
            fn collect_notes<'a>(
                folder: &'a DocumentFolderNode,
                docs: &mut Vec<&'a crate::content::Document>,
            ) {
                if let Some(DocumentLeafNode::Document(doc)) = &folder.index {
                    docs.push(doc.as_ref());
                }
                for child in folder.children.values() {
                    match child {
                        DocumentNode::Folder(folder) => collect_notes(folder, docs),
                        DocumentNode::Leaf(DocumentLeafNode::Document(document)) => {
                            docs.push(document.as_ref())
                        }
                        DocumentNode::Leaf(DocumentLeafNode::Redirect(_)) => {}
                    }
                }
            }
            collect_notes(&content.notes.documents, &mut all_docs);

            all_docs.par_iter().try_for_each(|doc| {
                let post_output_dir = doc.route_path().dir_path(&output_dir);
                for path in &doc.files {
                    if self.needs_preview(path) {
                        let filename = Path::new(path.file_name().unwrap());

                        let preview_filename = suffixed_path(filename, "_preview");
                        let preview_output =
                            post_output_dir.join(preview_filename.file_name().unwrap());
                        self.write_preview(
                            path,
                            &preview_output,
                            PREVIEW_MAX_DIMENSION,
                            PREVIEW_MAX_DIMENSION,
                        )
                        .with_context(|| format!("failed to generate preview for {path:?}"))?;

                        let small_filename = suffixed_path(filename, "_small");
                        let small_output =
                            post_output_dir.join(small_filename.file_name().unwrap());
                        self.write_preview(path, &small_output, SMALL_PREVIEW_WIDTH, u32::MAX)
                            .with_context(|| {
                                format!("failed to generate small preview for {path:?}")
                            })?;
                    }
                }
                anyhow::Ok(())
            })
        })
    }
}
impl ImageStore {
    /// Generate a preview of a source image, fit within `max_width` by `max_height`.
    fn write_preview(
        &self,
        source: &Path,
        preview_output_path: &Path,
        max_width: u32,
        max_height: u32,
    ) -> anyhow::Result<bool> {
        if !self.needs_preview(source) {
            return Ok(false);
        }
        let img = image::ImageReader::open(source)?.decode()?;
        let resized = img.resize(max_width, max_height, image::imageops::FilterType::Lanczos3);
        resized.save(preview_output_path)?;
        Ok(true)
    }
}

/// Returns a suffixed path for an image (e.g. `foo.png` with `_preview` -> `foo_preview.png`).
fn suffixed_path(path: &Path, suffix: &str) -> PathBuf {
    let stem = path.file_stem().unwrap().to_string_lossy();
    let ext = path.extension().unwrap().to_string_lossy();
    path.with_file_name(format!("{stem}{suffix}.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_are_beside_their_image() {
        for (url, preview, small) in [
            ("photo.png", "photo_preview.png", "photo_small.png"),
            ("./photo.jpg", "./photo_preview.jpg", "./photo_small.jpg"),
            (
                "../other/a.b.png",
                "../other/a.b_preview.png",
                "../other/a.b_small.png",
            ),
        ] {
            assert_eq!(preview_url(url), preview);
            assert_eq!(small_preview_url(url), small);
        }
        assert!(is_local_image("a/PHOTO.JPG"));
        for url in [
            "clip.mp4",
            "https://example.com/a.png",
            "//example.com/a.png",
            "",
        ] {
            assert!(!is_local_image(url), "{url}");
        }
    }
}
