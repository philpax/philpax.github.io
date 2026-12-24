//! The parts of the site: what each is called, where it is, and which colours it has.

use paxsite_content::{DocumentType, SitePage, Stream};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Stream(Stream),
    Notes,
    Tags,
    Credits,
}

impl Section {
    pub const ALL: [Self; 5] = {
        let [blog, updates, notes, tags] = Self::NAV;
        [blog, updates, notes, tags, Self::Credits]
    };

    /// Those that the navigation links to, in order. A link to one has its colour and its mark.
    pub const NAV: [Self; 4] = [
        Self::Stream(Stream::Blog),
        Self::Stream(Stream::Updates),
        Self::Notes,
        Self::Tags,
    ];

    /// The section that a document is in, unless it's a part of the front page.
    pub fn of(document_type: DocumentType) -> Option<Self> {
        match document_type {
            DocumentType::Post(stream) => Some(Self::Stream(stream)),
            DocumentType::Note => Some(Self::Notes),
            DocumentType::Page(SitePage::Credits) => Some(Self::Credits),
            DocumentType::Page(SitePage::About) => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Stream(Stream::Blog) => "Writing",
            Self::Stream(Stream::Updates) => "Updates",
            Self::Notes => "Notes",
            Self::Tags => "Tags",
            Self::Credits => "Credits",
        }
    }

    /// The line under the name, on its page and in its preview. The notes' page is a note, which
    /// has none.
    pub fn lede(self) -> Option<&'static str> {
        match self {
            Self::Stream(Stream::Blog) => Some("slightly more thought-out pieces"),
            Self::Stream(Stream::Updates) => Some("what I've been up to"),
            Self::Notes => None,
            Self::Tags => Some("all tags across the 'site"),
            Self::Credits => Some("who’s to blame for this, then?"),
        }
    }

    /// What one of the documents in it is called, if it holds any.
    pub fn document(self) -> Option<&'static str> {
        match self {
            Self::Stream(Stream::Blog) => Some("Post"),
            Self::Stream(Stream::Updates) => Some("Update"),
            Self::Notes => Some("Note"),
            Self::Tags | Self::Credits => None,
        }
    }

    /// The first part of the URLs in it. The stylesheet knows it by this name
    /// (`data-section`).
    pub fn directory(self) -> &'static str {
        match self {
            Self::Stream(stream) => stream.dir_name(),
            Self::Notes => "notes",
            Self::Tags => "tags",
            Self::Credits => "credits",
        }
    }

    /// The name of its colours and its mark among the tokens, such as `--c-post`.
    pub fn token(self) -> &'static str {
        match self {
            Self::Stream(Stream::Blog) => "post",
            Self::Stream(Stream::Updates) => "update",
            Self::Notes => "note",
            Self::Tags => "tag",
            Self::Credits => "credits",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::styles::site_sources;

    #[test]
    fn the_sheet_has_the_colours_of_every_section() {
        let sheet: String = site_sources().into_values().collect();
        let has = |rule: String| assert!(sheet.contains(&rule), "the sheet has no {rule}");
        for section in Section::ALL {
            has(format!("[data-section='{}'] {{", section.directory()));
            has(format!("--c-{}-solid: ", section.token()));
        }
        for section in Section::NAV {
            has(format!(".link-{} {{", section.token()));
        }
    }
}
