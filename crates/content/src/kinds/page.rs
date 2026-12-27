//! A section that is one document, such as the credits.

use std::path::{Path, PathBuf};

use paxsite_engine::{Cx, Diagnostic, files};

use crate::{CONTENT_DIR, DocumentFile, Location, MD_EXTENSION, SectionId};

pub(super) fn locate(section: SectionId, path: &Path) -> Option<Location> {
    (path == self::path(section)).then(|| Location {
        section: Some(section),
        id: vec![],
        display_path: vec![section.title.to_string()],
    })
}

pub(super) async fn document(cx: &Cx, section: SectionId) -> Option<DocumentFile> {
    let path = path(section);
    if !*cx.get(files::exists(&path)).await {
        cx.report(Diagnostic::error(path, "there is no such file"));
        return None;
    }
    DocumentFile::at(&path)
}

// --- Private implementation details ---

fn path(section: SectionId) -> PathBuf {
    let path = Path::new(CONTENT_DIR).join(section.name);
    path.with_extension(MD_EXTENSION)
}
