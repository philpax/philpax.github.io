//! The files that are published as they are.

use std::path::Path;

use paxsite_engine::{Cx, Level, Query};

use super::{
    files::files_in,
    inputs::Dir,
    outputs::{Output, Part, Rank},
};
use crate::{diagnostics::Diagnostic, layout};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StaticFiles;

/// The directories that they are in, from the site root.
pub const DIRECTORIES: [(&str, Rank); 2] = [
    (layout::STATIC, Rank::Static),
    (paxsite_music::STATIC_PATH, Rank::Baked),
];

impl Query for StaticFiles {
    type Output = Part;
    const LEVEL: Level = Level::above(&[]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let mut files = Part::default();
        for (directory, rank) in DIRECTORIES {
            let directory = Path::new(directory);
            if cx.input(Dir(directory.to_path_buf())).is_none() {
                files.gap(Diagnostic::error(directory, "there is no such directory"));
            }
            for file in files_in(&cx, directory) {
                let path = file.strip_prefix(directory).unwrap_or(&file).to_path_buf();
                files.add(path, rank, Output::File(file.clone()), Some(&file));
            }
        }
        files
    }
}
