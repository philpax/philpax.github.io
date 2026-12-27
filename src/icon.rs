//! The site's icon, in the sizes that are served.

use std::path::PathBuf;

use anyhow::Context as _;
use image::ImageFormat;
use paxsite_engine::{Disk, Make, Source};
use serde::Serialize;

use crate::{
    resize::{self, Size},
    route::Asset,
};

/// The original, from the site root.
pub const SOURCE: &str = "assets/source/icon.png";
/// The width of `icon.png`.
const SIZE: u32 = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Icon {
    source: Source,
    size: u32,
    /// Whether to make an ICO file rather than a PNG.
    favicon: bool,
}

impl Icon {
    /// Every size that is served, with its path from the root of the output.
    pub fn all(source: &Source) -> [(PathBuf, Self); 2] {
        [(Asset::Icon, SIZE, false), (Asset::Favicon, 32, true)].map(|(asset, size, favicon)| {
            let icon = Self {
                source: source.clone(),
                size,
                favicon,
            };
            (asset.output(), icon)
        })
    }
}

impl Make for Icon {
    const KIND: &'static str = "icon";
    /// The icon can be PNG or ICO.
    const EXTENSION: &'static str = "image";

    fn sources(&self) -> Vec<&Source> {
        vec![&self.source]
    }

    fn make(&self, disk: &dyn Disk) -> anyhow::Result<Vec<u8>> {
        let format = match self.favicon {
            true => ImageFormat::Ico,
            false => ImageFormat::Png,
        };
        let size = Size {
            width: self.size,
            height: self.size,
        };
        resize::resized(&self.source.read(disk)?, size, format).context("failed to read the icon")
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use paxsite_engine::{LocalDisk, sha256};

    use super::*;

    #[test]
    fn sizes_and_formats() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = Source {
            path: SOURCE.into(),
            hash: sha256(&std::fs::read(root.join(SOURCE)).unwrap()),
        };
        let icons = Icon::all(&source).map(|(path, icon)| {
            let made = icon.make(&LocalDisk { root: root.into() }).unwrap();
            let format = image::guess_format(&made).unwrap();
            let size = match format {
                // Read from the header: `image` only opens ICO files that have transparency.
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
