//! What the file of a document says.

use anyhow::Context;
use serde::Deserialize;

use crate::{
    frontmatter,
    location::{DocumentType, Location},
    tags::Tag,
};

/// Divides the start of a document, which is its description, from the rest.
pub const MORE_SEPARATOR: &str = "<!-- more -->";

/// What is at the place of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Document(Box<ParsedDocument>),
    /// A note that only redirects, to a path from its directory.
    Redirect(String),
}

/// What a document's file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDocument {
    /// Without `last_modified`, nor a note's `datetime`: the file doesn't give those.
    pub metadata: DocumentMetadata,
    /// Raw markdown text before the more separator (or the entire content if none).
    pub description_raw: String,
    /// Raw markdown text after the more separator, if present.
    pub rest_of_content_raw: Option<String>,
}

impl Source {
    /// Parses the text of the file at `location`.
    pub fn parse(text: &str, location: &Location) -> anyhow::Result<Self> {
        let (metadata, content_raw) = match location.document_type {
            DocumentType::Note => {
                if let Some(target) = text.trim().strip_prefix(REDIRECT_PREFIX) {
                    return Ok(Self::Redirect(target.trim().to_string()));
                }
                parse_note(text, location).context("invalid note frontmatter")?
            }
            DocumentType::Post(_) | DocumentType::Page => {
                let split = frontmatter::split(text)?;
                let (metadata, content) =
                    split.context("invalid markdown file: missing front matter")?;
                (parse_toml(metadata)?, content)
            }
        };
        let (description_raw, rest_of_content_raw) = match content_raw.split_once(MORE_SEPARATOR) {
            Some((desc, rest)) => (desc.trim().to_string(), Some(rest.trim().to_string())),
            None => (content_raw.to_string(), None),
        };
        Ok(Self::Document(Box::new(ParsedDocument {
            metadata,
            description_raw,
            rest_of_content_raw,
        })))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DocumentMetadata {
    pub title: String,
    pub short: Option<String>,
    /// Optional plain-text author credit, separate from the document body.
    pub authored_by: Option<String>,
    #[serde(with = "toml_datetime_compat", default)]
    pub datetime: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(skip)]
    pub last_modified: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    pub draft: bool,
    /// Optional project lifecycle state. Notes only; absent means unstated.
    pub status: Option<ProjectStatus>,
    pub taxonomies: Option<DocumentTaxonomies>,
    /// Present once this document has been published as a `site.standard.document`
    /// record on the PDS. Drives the `<link rel="site.standard.document">` tag and
    /// the staleness check in the pre-push hook.
    #[serde(default)]
    pub standard_site: Option<StandardSite>,
}

impl DocumentMetadata {
    /// Metadata with nothing but a title.
    pub fn titled(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            short: None,
            authored_by: None,
            datetime: None,
            last_modified: None,
            draft: false,
            status: None,
            taxonomies: None,
            standard_site: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StandardSite {
    /// AT-URI of the document record, e.g. `at://did:plc:.../site.standard.document/<rkey>`.
    pub uri: String,
    /// Fingerprint of the document content at the time the record was last written
    /// (see [`crate::standard_site::fingerprint`]). A mismatch means the record is stale.
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DocumentTaxonomies {
    pub tags: Vec<Tag>,
}

/// A project's lifecycle state, from a note's frontmatter.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectStatus {
    pub kind: ProjectStatusKind,
    /// Year the project reached this state, when it is known.
    pub year: Option<i32>,
}

/// Where a project has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectStatusKind {
    Active,
    Done,
    Paused,
    Abandoned,
}

impl ProjectStatus {
    /// An active project has nothing to date, so a year beside one is a mistake.
    fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            !(self.kind == ProjectStatusKind::Active && self.year.is_some()),
            "an active status does not take a year"
        );
        Ok(())
    }
}

impl ProjectStatusKind {
    /// The name shown in metadata, matching the frontmatter spelling.
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Done => "done",
            Self::Paused => "paused",
            Self::Abandoned => "abandoned",
        }
    }
}

// --- Private implementation details ---

const REDIRECT_PREFIX: &str = "#REDIRECT=";

/// The metadata of a note, whose name comes from its file, and its content.
fn parse_note<'a>(
    text: &'a str,
    location: &Location,
) -> anyhow::Result<(DocumentMetadata, &'a str)> {
    let metadata = DocumentMetadata::titled(location.title());
    let Some((frontmatter, content)) = frontmatter::split(text)? else {
        return Ok((metadata, text));
    };
    let frontmatter: NoteFrontmatter = parse_toml(frontmatter)?;
    if let Some(status) = &frontmatter.status {
        status.validate()?;
    }
    let metadata = DocumentMetadata {
        authored_by: frontmatter.authored_by,
        status: frontmatter.status,
        taxonomies: frontmatter.taxonomies,
        ..metadata
    };
    Ok((metadata, content))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteFrontmatter {
    authored_by: Option<String>,
    status: Option<ProjectStatus>,
    taxonomies: Option<DocumentTaxonomies>,
}

/// Parses frontmatter. Its errors count the lines from the start of the file, which is the
/// delimiter's.
fn parse_toml<T: serde::de::DeserializeOwned>(frontmatter: &str) -> anyhow::Result<T> {
    Ok(toml::from_str(&format!("\n{frontmatter}"))?)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{FrontMatter, md};

    fn parse(path: &str, text: &str) -> anyhow::Result<ParsedDocument> {
        let location = Location::of(Path::new(path)).unwrap();
        match Source::parse(text, &location)? {
            Source::Document(document) => Ok(*document),
            Source::Redirect(target) => anyhow::bail!("it redirects to {target}"),
        }
    }

    fn note(text: &str) -> anyhow::Result<ParsedDocument> {
        parse("content/notes/Projects/blackbird.md", text)
    }

    #[test]
    fn project_status_reads_a_table_with_and_without_a_year() {
        let yearless = ["+++", r#"status = { kind = "active" }"#, "+++", ""].join("\n");
        let metadata = note(&yearless).unwrap().metadata;
        assert_eq!(
            metadata.status,
            Some(ProjectStatus {
                kind: ProjectStatusKind::Active,
                year: None
            })
        );

        let dated = [
            "+++",
            r#"status = { kind = "paused", year = 2019 }"#,
            "+++",
            "",
        ]
        .join("\n");
        let metadata = note(&dated).unwrap().metadata;
        assert_eq!(
            metadata.status,
            Some(ProjectStatus {
                kind: ProjectStatusKind::Paused,
                year: Some(2019)
            })
        );
    }

    #[test]
    fn project_status_rejects_a_bare_kind() {
        let bare = ["+++", r#"status = "active""#, "+++", ""].join("\n");
        assert!(note(&bare).is_err());
    }

    #[test]
    fn project_status_rejects_a_year_on_active() {
        let active_with_year = [
            "+++",
            r#"status = { kind = "active", year = 2019 }"#,
            "+++",
            "",
        ]
        .join("\n");
        assert!(note(&active_with_year).is_err());
    }

    #[test]
    fn project_status_is_shown_as_it_is_written() {
        for kind in [
            ProjectStatusKind::Active,
            ProjectStatusKind::Done,
            ProjectStatusKind::Paused,
            ProjectStatusKind::Abandoned,
        ] {
            let label = kind.label();
            let text = format!("+++\nstatus = {{ kind = \"{label}\" }}\n+++\n");
            assert_eq!(note(&text).unwrap().metadata.status.unwrap().kind, kind);
        }
    }

    #[test]
    fn note_frontmatter_is_optional_and_preserves_plain_markdown() {
        for body in [
            "",
            "Plain note.\n",
            "Intro\n\n+++\n\nBody\n",
            "++++\nBody",
            "    +++\n    [taxonomies]\n    tags = [\"blackbird\"]\n    +++\n",
            "    +++\n    unterminated code example\n",
        ] {
            let note = note(body).unwrap();
            assert_eq!(note.metadata, DocumentMetadata::titled("blackbird"));
            assert_eq!(note.description_raw, body);
        }
    }

    #[test]
    fn note_frontmatter_supports_tags_and_windows_newlines() {
        for newline in ["\n", "\r\n"] {
            let file = [
                "+++",
                "[taxonomies]",
                "tags = [\"blackbird\", \"music\"]",
                "+++",
                "",
                "Note.",
            ]
            .join(newline);
            let note = note(&file).unwrap();
            let tags = note.metadata.taxonomies.unwrap().tags;
            assert_eq!(tags, ["blackbird", "music"]);
            assert!(note.metadata.authored_by.is_none());
            assert_eq!(note.description_raw, format!("{newline}Note."));
        }
        let empty = note("+++\n+++").unwrap();
        assert_eq!(empty.metadata, DocumentMetadata::titled("blackbird"));
        assert!(empty.description_raw.is_empty());
    }

    #[test]
    fn note_frontmatter_supports_author_credits_with_or_without_tags() {
        for newline in ["\n", "\r\n"] {
            for tags in [false, true] {
                let mut lines = vec!["+++", "authored_by = \"Claude Opus 5.5\""];
                if tags {
                    lines.extend(["[taxonomies]", "tags = [\"ai\"]"]);
                }
                lines.extend(["+++", "", "## Abstract", "", "The idea."]);
                let note = note(&lines.join(newline)).unwrap();
                let author = note.metadata.authored_by.as_deref();
                assert_eq!(author, Some("Claude Opus 5.5"));
                assert_eq!(note.metadata.taxonomies.is_some(), tags);
                let body = note.description_raw;
                assert!(body.starts_with(&format!("{newline}## Abstract")));
                assert_eq!(
                    md::note_excerpt(&md::parse_markdown(&body)).as_deref(),
                    Some("The idea.")
                );
            }
        }
    }

    /// The names of the keys are in two places: here, and where they are set.
    #[test]
    fn what_is_set_in_frontmatter_is_read_back() {
        let datetime = chrono::DateTime::from_timestamp(1_738_454_400, 0).unwrap();
        let mut post = FrontMatter::new("Text.");
        post.set_title("A \"quoted\" title");
        post.set_short(Some("Short < &"));
        post.set_datetime(datetime);
        post.set_draft(true);
        post.set_tags(&["ai".into(), "meta".into()]).unwrap();
        post.set_standard_site("at://a/b", "c").unwrap();
        let read = parse("content/blog/a/index.md", &post.to_string()).unwrap();
        assert_eq!(read.description_raw, "Text.");
        assert_eq!(
            read.metadata,
            DocumentMetadata {
                short: Some("Short < &".into()),
                datetime: Some(datetime),
                draft: true,
                taxonomies: Some(DocumentTaxonomies {
                    tags: vec!["ai".into(), "meta".into()],
                }),
                standard_site: Some(StandardSite {
                    uri: "at://a/b".into(),
                    hash: "c".into(),
                }),
                ..DocumentMetadata::titled("A \"quoted\" title")
            }
        );
    }

    #[test]
    fn errors_in_frontmatter_give_the_line_of_the_file() {
        for (path, text) in [
            (
                "content/blog/a/index.md",
                "+++\ntitle = \"A\"\ndraft = maybe\n+++\n",
            ),
            (
                "content/notes/A.md",
                "+++\nauthored_by = \"A\"\ntaxonomies = maybe\n+++\n",
            ),
        ] {
            let error = format!("{:#}", parse(path, text).unwrap_err());
            assert!(error.contains("line 3"), "{error}");
        }
    }

    #[test]
    fn note_frontmatter_rejects_invalid_metadata() {
        for file in [
            "+++\n[taxonomies]\ntags = [\"blackbird\"]",
            "+++\n[taxonomies]\ntags = 1\n+++\n",
            "+++\nnot valid toml\n+++\n",
            "+++\ntitle = \"Override\"\n+++\n",
            "+++\ndatetime = 2000-01-01T00:00:00Z\n+++\n",
            "+++\ndraft = true\n+++\n",
            "+++\nauthored_by = 123\n+++\n",
        ] {
            assert!(note(file).is_err(), "{file}");
        }
    }

    #[test]
    fn tagged_note_keeps_derived_metadata_and_more_separator() {
        let text = "+++\nauthored_by = \"GLM-5.3-Flash\"\n[taxonomies]\ntags = [\"blackbird\"]\n\
                    +++\n\nIntroduction.\n\n<!-- more -->\n\nDetails.\n";
        let expected = ParsedDocument {
            metadata: DocumentMetadata {
                authored_by: Some("GLM-5.3-Flash".into()),
                taxonomies: Some(DocumentTaxonomies {
                    tags: vec!["blackbird".into()],
                }),
                ..DocumentMetadata::titled("blackbird")
            },
            description_raw: "Introduction.".into(),
            rest_of_content_raw: Some("Details.".into()),
        };
        assert_eq!(note(text).unwrap(), expected);
    }

    #[test]
    fn only_notes_redirect() {
        let text = "\n#REDIRECT= ../Other.md \n";
        let location = |path: &str| Location::of(Path::new(path)).unwrap();
        assert_eq!(
            Source::parse(text, &location("content/notes/A.md")).unwrap(),
            Source::Redirect("../Other.md".into())
        );
        assert!(Source::parse(text, &location("content/blog/a/index.md")).is_err());
    }
}
