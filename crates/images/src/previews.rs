//! Smaller versions of large images, for pages to show in their place.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use image::ImageFormat;
use paxsite_engine::{Disk, Make, Source};
use serde::Serialize;

use crate::resize::{self, Size};

/// Images larger than this in either dimension get a resized preview.
const PREVIEW_MAX_DIMENSION: u32 = 1536;
/// Small preview width: 2x the widest CityPoster display width (~27rem).
const SMALL_PREVIEW_WIDTH: u32 = 864;

/// Whether an image is of a kind that has previews, and large enough at this size.
pub fn needs_preview(path: &Path, size: Size) -> bool {
    may_have_previews(path) && size.width.max(size.height) > PREVIEW_MAX_DIMENSION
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

/// Whether a file is an image of a kind that has previews, by its name.
pub fn may_have_previews(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_lowercase().as_str()))
}

/// A smaller version of an image, in the same format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Preview {
    source: Source,
    max: Size,
}

impl Preview {
    /// Both previews of an image.
    pub fn both(source: &Source) -> [PreviewFile; 2] {
        let name = Path::new(source.path.file_name().unwrap_or_default());
        let preview = |suffix, width, height| PreviewFile {
            name: suffixed_path(name, suffix),
            preview: Self {
                source: source.clone(),
                max: Size { width, height },
            },
        };
        [
            preview("_preview", PREVIEW_MAX_DIMENSION, PREVIEW_MAX_DIMENSION),
            preview("_small", SMALL_PREVIEW_WIDTH, u32::MAX),
        ]
    }
}

/// A preview with the name of its file.
pub struct PreviewFile {
    pub name: PathBuf,
    pub preview: Preview,
}

impl Make for Preview {
    const KIND: &'static str = "preview";
    /// It can be any of several formats.
    const EXTENSION: &'static str = "image";

    fn sources(&self) -> Vec<&Source> {
        vec![&self.source]
    }

    fn make(&self, disk: &dyn Disk) -> anyhow::Result<Vec<u8>> {
        let format = ImageFormat::from_path(&self.source.path)?;
        resize::resized(&self.source.read(disk)?, self.max, format)
            .with_context(|| format!("failed to resize {:?}", self.source.path))
    }
}

// --- Private implementation details ---

/// Those that `image` is built to read and write. A GIF would lose its animation, and a WebP
/// would grow, since `image` can only write it without loss: both are served as they are.
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg"];

/// `foo.png` with `_preview` is `foo_preview.png`.
fn suffixed_path(path: &Path, suffix: &str) -> PathBuf {
    let stem = path.file_stem().unwrap().to_string_lossy();
    let ext = path.extension().unwrap().to_string_lossy();
    path.with_file_name(format!("{stem}{suffix}.{ext}"))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use paxsite_engine::{LocalDisk, sha256};
    use paxsite_testing::TestDir;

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
    }

    #[test]
    fn only_large_images_that_can_be_resized_have_previews() {
        for (path, width, height, is_needed) in [
            ("a/photo.png", 1537, 1, true),
            ("a/photo.JPG", 1, 1537, true),
            ("a/photo.jpg", 1536, 1536, false),
            ("a/moving.gif", 2000, 2000, false),
            ("a/photo.webp", 2000, 2000, false),
        ] {
            let size = Size { width, height };
            assert_eq!(needs_preview(Path::new(path), size), is_needed, "{path}");
        }
    }

    #[test]
    fn previews_fit_their_size_and_keep_their_format() {
        let directory = TestDir::new("previews");
        let mut contents = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2000, 1000)
            .write_to(&mut contents, ImageFormat::Png)
            .unwrap();
        std::fs::write(directory.path().join("wide.png"), contents.get_ref()).unwrap();

        let source = Source {
            path: "wide.png".into(),
            hash: sha256(contents.get_ref()),
        };
        let disk = LocalDisk {
            root: directory.path().into(),
        };
        let previews = Preview::both(&source).map(|PreviewFile { name, preview }| {
            let made = preview.make(&disk).unwrap();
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
