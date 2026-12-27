//! The sections of the site. To add one, add a row to [`sections`], a stylesheet with its name to
//! `assets/styles/sections/`, and its documents to `content/`.

use std::{fmt, ops::Deref};

use crate::{CONFIG, Kind};

/// A part of the site at the top level.
pub struct Section {
    /// Names its directory or file in `content/` and its stylesheet, and starts its URLs. It is
    /// `data-section` in the HTML.
    pub name: &'static str,
    pub title: &'static str,
    /// The line under the title.
    pub lede: Option<&'static str>,
    /// What one of its documents is called, if it has any.
    pub noun: Option<&'static str>,
    pub kind: Kind,
    /// What search engines and link previews show of its own page. Without it, they show the
    /// description of the site, and only the site's name as the title.
    pub description: Option<String>,
    /// The description of its RSS feed, if it has one.
    pub feed: Option<String>,
    /// Links to a section in the navigation have its colour and its icon.
    pub in_nav: bool,
    pub on_front_page: Option<FrontPage>,
}

/// The block on the front page with the newest documents of a section.
pub struct FrontPage {
    pub title: &'static str,
    pub count: usize,
    pub style: ListStyle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListStyle {
    /// Each document with its description, its date and its tags.
    Summaries,
    /// A line for each document, with its date.
    Dated,
}

pub(crate) fn sections(author: &str, tagline: &str, description: &str) -> Vec<Section> {
    vec![
        Section {
            name: "blog",
            title: "Writing",
            lede: Some("slightly more thought-out pieces"),
            noun: Some("Post"),
            kind: Kind::Posts,
            description: None,
            feed: Some(description.to_string()),
            in_nav: true,
            on_front_page: Some(FrontPage {
                title: "Recent writing",
                count: 3,
                style: ListStyle::Summaries,
            }),
        },
        Section {
            name: "updates",
            title: "Updates",
            lede: Some("what I've been up to"),
            noun: Some("Update"),
            kind: Kind::Posts,
            description: Some(format!("All updates from {author}")),
            feed: Some(format!(
                "More-frequent, less-formal updates from {author}, {tagline}"
            )),
            in_nav: true,
            on_front_page: Some(FrontPage {
                title: "Updates",
                count: 5,
                style: ListStyle::Dated,
            }),
        },
        Section {
            name: "notes",
            title: "Notes",
            lede: None,
            noun: Some("Note"),
            kind: Kind::Notes,
            description: None,
            feed: None,
            in_nav: true,
            on_front_page: Some(FrontPage {
                title: "Notes",
                count: 5,
                style: ListStyle::Dated,
            }),
        },
        Section {
            name: "tags",
            title: "Tags",
            lede: Some("all tags across the 'site"),
            noun: None,
            kind: Kind::Tags,
            description: Some(format!("All tags on {author}")),
            feed: None,
            in_nav: true,
            on_front_page: None,
        },
        Section {
            name: "credits",
            title: "Credits",
            lede: Some("who’s to blame for this, then?"),
            noun: None,
            kind: Kind::Page,
            description: None,
            feed: None,
            in_nav: false,
            on_front_page: None,
        },
    ]
}

/// One of the sections in [`CONFIG`]. It gives the [`Section`] itself.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SectionId(usize);

impl SectionId {
    /// For a link to this section in particular. Whatever deals with all sections, or with all of
    /// a kind, should use [`Config::sections`](crate::Config::sections).
    ///
    /// # Panics
    ///
    /// If there is no section of this name.
    pub fn named(name: &str) -> Self {
        let section = CONFIG.sections().find(|section| section.name == name);
        section.unwrap_or_else(|| panic!("there is no section {name:?}"))
    }

    pub(crate) fn all(count: usize) -> impl Iterator<Item = Self> + Clone {
        (0..count).map(Self)
    }
}

impl Deref for SectionId {
    type Target = Section;

    fn deref(&self) -> &Section {
        &CONFIG.table[self.0]
    }
}

impl fmt::Debug for SectionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn names_are_addresses_and_used_once() {
        let names: Vec<_> = CONFIG.sections().map(|section| section.name).collect();
        assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), names.len());
        for name in names {
            assert_eq!(crate::slugify(name), name);
            assert_eq!(SectionId::named(name).name, name);
        }
    }
}
