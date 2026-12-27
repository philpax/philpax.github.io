//! The files that are published as they are.

use paxsite_content::{files_below, required_entries};
use paxsite_engine::{Cx, query};

use super::{
    layout,
    outputs::{File, Output},
    paths::OutputPath,
};

/// The directories whose files are published where they are in them, from the site root.
pub const DIRECTORIES: [&str; 2] = [layout::STATIC, paxsite_music::STATIC_PATH];

/// The files that are published as they are.
#[query]
pub async fn static_files(cx: &Cx) -> Vec<File> {
    let mut files = Vec::new();
    for directory in DIRECTORIES {
        required_entries(cx, directory.into()).await;
        for file in cx.get(files_below(directory)).await.iter() {
            let path = file.strip_prefix(directory).unwrap_or(file);
            files.push(File::new(
                OutputPath::new(path),
                Output::File(file.clone()),
                Some(file),
            ));
        }
    }
    files
}
