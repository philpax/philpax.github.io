//! The site's icon, in the sizes that are served.

use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use image::{ImageFormat, imageops::FilterType};
use paxsite_engine::Make;
use serde::Serialize;

use crate::{
    Route,
    artifacts::{self, Source},
};

/// The original, from the site root.
pub const SOURCE: &str = "assets/source/icon.png";

/// The icon, resized.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Icon {
    source: Source,
    size: u32,
    /// A favicon is an ICO file, and anything else PNG.
    favicon: bool,
}

impl Icon {
    /// Every version that is served, with the path of its file in the output.
    pub fn all(source: &Source) -> [(PathBuf, Self); 2] {
        [(Route::Icon, SIZE, false), (Route::Favicon, 32, true)].map(|(route, size, favicon)| {
            let icon = Self {
                source: source.clone(),
                size,
                favicon,
            };
            (route.route_path().file_path(Path::new("")), icon)
        })
    }
}

impl Make for Icon {
    const KIND: &'static str = "icon";
    /// It can be either of two formats.
    const EXTENSION: &'static str = "image";

    fn version() -> String {
        /// To raise when upgrading `image`.
        const DEPENDENCIES: u32 = 1;
        artifacts::version(&[include_str!("icon.rs")], DEPENDENCIES)
    }

    fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>> {
        let format = match self.favicon {
            true => ImageFormat::Ico,
            false => ImageFormat::Png,
        };
        resized(&self.source.read(root)?, self.size, format)
    }
}

/// The width of the icon as pages show it.
pub const SIZE: u32 = 128;

/// The original in `source`, resized to `size`.
pub fn resized(source: &[u8], size: u32, format: ImageFormat) -> anyhow::Result<Vec<u8>> {
    let mut icon = Cursor::new(Vec::new());
    image::load_from_memory(source)
        .context("failed to read the icon")?
        .resize(size, size, FilterType::Lanczos3)
        .write_to(&mut icon, format)?;
    Ok(icon.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_formats() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = Source {
            path: SOURCE.into(),
            hash: artifacts::sha256(&std::fs::read(root.join(SOURCE)).unwrap()),
        };
        let icons = Icon::all(&source).map(|(path, icon)| {
            let made = icon.make(root).unwrap();
            let format = image::guess_format(&made).unwrap();
            let size = match format {
                // From its header. `image` only opens those that have transparency.
                ImageFormat::Ico => (made[6].into(), made[7].into()),
                _ => {
                    let made = image::load_from_memory(&made).unwrap();
                    (made.width(), made.height())
                }
            };
            (path, format, size)
        });
        assert_eq!(
            icons,
            [
                ("icon.png".into(), ImageFormat::Png, (128, 128)),
                ("favicon.ico".into(), ImageFormat::Ico, (32, 32)),
            ]
        );
    }
}
