//! Smaller versions of large images, for pages to show in their place.

use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use image::{ImageFormat, ImageReader, imageops::FilterType};
use paxsite_engine::Make;
use serde::Serialize;

use crate::artifacts;

/// Images larger than this in either dimension get a resized preview.
const PREVIEW_MAX_DIMENSION: u32 = 1536;
/// Small preview width: 2x the widest CityPoster display width (~27rem).
const SMALL_PREVIEW_WIDTH: u32 = 864;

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

/// A smaller version of an image, in the same format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Preview {
    /// The image, from the site root.
    source: PathBuf,
    /// The SHA-256 of the image.
    hash: String,
    max_width: u32,
    max_height: u32,
}

impl Preview {
    /// Both previews of the image at `source`, each with the name of its file.
    pub fn both(source: &Path, hash: &str) -> [(PathBuf, Self); 2] {
        let sizes = [
            ("_preview", PREVIEW_MAX_DIMENSION, PREVIEW_MAX_DIMENSION),
            ("_small", SMALL_PREVIEW_WIDTH, u32::MAX),
        ];
        let name = Path::new(source.file_name().unwrap_or_default());
        sizes.map(|(suffix, max_width, max_height)| {
            let preview = Self {
                source: source.to_path_buf(),
                hash: hash.to_string(),
                max_width,
                max_height,
            };
            (suffixed_path(name, suffix), preview)
        })
    }
}

impl Make for Preview {
    const KIND: &'static str = "preview";
    /// It can be any of several formats.
    const EXTENSION: &'static str = "image";

    fn version() -> String {
        /// To raise when upgrading `image`.
        const DEPENDENCIES: u32 = 1;
        artifacts::version(&[include_str!("previews.rs")], DEPENDENCIES)
    }

    fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>> {
        let contents = artifacts::read_source(&root.join(&self.source), &self.hash)?;
        let format = ImageFormat::from_path(&self.source)?;
        let mut preview = Cursor::new(Vec::new());
        ImageReader::with_format(Cursor::new(contents), format)
            .decode()
            .and_then(|image| {
                image
                    .resize(self.max_width, self.max_height, FilterType::Lanczos3)
                    .write_to(&mut preview, format)
            })
            .with_context(|| format!("failed to resize {:?}", self.source))?;
        Ok(preview.into_inner())
    }
}

// --- Private implementation details ---

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

/// Returns whether the given path has an image extension.
fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_lowercase().as_str()))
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
    use crate::test_dir::TestDir;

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

    #[test]
    fn previews_fit_their_size_and_keep_their_format() {
        let directory = TestDir::new("previews");
        let source = Path::new("wide.png");
        let mut contents = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2000, 1000)
            .write_to(&mut contents, ImageFormat::Png)
            .unwrap();
        std::fs::write(directory.path().join(source), contents.get_ref()).unwrap();

        let hash = artifacts::sha256(contents.get_ref());
        let previews = Preview::both(source, &hash).map(|(name, preview)| {
            let made = preview.make(directory.path()).unwrap();
            assert_eq!(image::guess_format(&made).unwrap(), ImageFormat::Png);
            let made = image::load_from_memory(&made).unwrap();
            (name, made.width(), made.height())
        });
        assert_eq!(
            previews,
            [
                ("wide_preview.png".into(), 1536, 768),
                ("wide_small.png".into(), 864, 432),
            ]
        );
    }
}
