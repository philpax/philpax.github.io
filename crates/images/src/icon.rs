//! The site's icon, in the sizes that are served.

use anyhow::Context as _;
use image::ImageFormat;
use paxsite_engine::{Disk, Make, Source};
use serde::Serialize;

use crate::resize::{self, Size};

/// The original, from the site root.
pub const SOURCE: &str = "assets/source/icon.png";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Icon {
    source: Source,
    size: u32,
    /// Whether to make an ICO file rather than a PNG.
    favicon: bool,
}

impl Icon {
    /// The icon that pages show, as a PNG.
    pub fn large(source: Source) -> Self {
        Self {
            source,
            size: 128,
            favicon: false,
        }
    }

    /// The icon for browsers to show beside the title of a page.
    pub fn favicon(source: Source) -> Self {
        Self {
            source,
            size: 32,
            favicon: true,
        }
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
    use paxsite_engine::{LocalDisk, sha256};

    use super::*;

    #[test]
    fn sizes_and_formats() {
        let disk = LocalDisk {
            root: paxsite_testing::repository().into(),
        };
        let source = Source {
            path: SOURCE.into(),
            hash: sha256(&disk.read(SOURCE.as_ref()).unwrap()),
        };
        let icons = [Icon::large(source.clone()), Icon::favicon(source)].map(|icon| {
            let made = icon.make(&disk).unwrap();
            let format = image::guess_format(&made).unwrap();
            let size = match format {
                // Read from the header: `image` only opens ICO files that have transparency.
                ImageFormat::Ico => (made[6].into(), made[7].into()),
                _ => {
                    let made = image::load_from_memory(&made).unwrap();
                    (made.width(), made.height())
                }
            };
            (format, size)
        });
        assert_eq!(
            icons,
            [(ImageFormat::Png, (128, 128)), (ImageFormat::Ico, (32, 32)),]
        );
    }
}
