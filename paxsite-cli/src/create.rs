//! Content creation flows (blog posts, updates, notes).

use std::path::{Path, PathBuf};

use inquire::Text;
use paxsite_content::{FrontMatter, MORE_SEPARATOR, Stream, note_path};

use crate::{
    content::{Content, read_tags},
    notes::{ensure_note_folder_indices, select_note_folder},
    prompts::{self, PostAnswers},
    util::{create_file, open_in_editor},
};

pub(crate) fn create_content(root: &Path) -> anyhow::Result<()> {
    let kinds = vec![
        ("Blog post", Some(Stream::Blog)),
        ("Update", Some(Stream::Updates)),
        ("Note", None),
    ];
    let path = match prompts::select("What would you like to create?", kinds)? {
        Some(stream) => {
            let answers = PostAnswers::ask(&read_tags(root)?, None)?;
            create_post(root, stream, &answers)?
        }
        None => {
            let title = Text::new("Title:").prompt()?;
            let folder = select_note_folder(&Content::read(root)?, &[])?;
            create_note(root, &folder, &title)?
        }
    };
    open_in_editor(&path)
}

// --- Private implementation details ---

/// Creates a draft, and gives the path of its file.
fn create_post(root: &Path, stream: Stream, answers: &PostAnswers) -> anyhow::Result<PathBuf> {
    let mut post = FrontMatter::new(&format!(
        "\nIntroduction paragraph.\n\n{MORE_SEPARATOR}\n\nFull content here.\n"
    ));
    answers.write(&mut post, None)?;
    post.set_draft(true);
    let path = root.join(stream.post_path(&answers.title)?);
    create_file(&path, &post.to_string())?;
    Ok(path)
}

/// Creates a note in a folder, and gives the path of its file.
fn create_note(root: &Path, folder: &[String], title: &str) -> anyhow::Result<PathBuf> {
    let path = root.join(note_path(&[folder, &[title.to_string()]].concat())?);
    let text = format!("Description here.\n\n{MORE_SEPARATOR}\n\nContent here.\n");
    create_file(&path, &text)?;
    ensure_note_folder_indices(root, folder)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;

    use super::*;
    use crate::test_site::TestSite;

    fn answers(title: &str) -> PostAnswers {
        PostAnswers {
            title: title.into(),
            short: "Short.".into(),
            datetime: DateTime::from_timestamp(1_738_454_400, 0),
            tags: vec!["ai".into()],
        }
    }

    #[test]
    fn a_new_post_is_a_draft_with_the_answers() {
        let site = TestSite::of(&[]);
        let path = create_post(site.root(), Stream::Updates, &answers("It's new!")).unwrap();
        let expected = "content/updates/its-new/index.md";
        assert_eq!(path, site.root().join(expected));
        assert_eq!(
            site.read(expected),
            "+++\ntitle = \"It's new!\"\nshort = \"Short.\"\ndatetime = 2025-02-02T00:00:00Z\n\
             draft = true\n\n[taxonomies]\ntags = [\"ai\"]\n+++\n\n\
             Introduction paragraph.\n\n<!-- more -->\n\nFull content here.\n"
        );
        let content = Content::read(site.root()).unwrap();
        assert_eq!(content.posts().count(), 1);
    }

    #[test]
    fn a_new_note_is_in_folders_with_pages() {
        let site = TestSite::of(&[]);
        let folder = ["Projects".to_string(), "Big ideas".to_string()];
        create_note(site.root(), &folder, "One more").unwrap();
        let content = Content::read(site.root()).unwrap();
        let labels: Vec<_> = content.notes().map(|note| note.label()).collect();
        assert_eq!(
            labels,
            [
                "[notes] Projects",
                "[notes] Projects · Big ideas",
                "[notes] Projects · Big ideas · One more",
            ]
        );
    }

    #[test]
    fn nothing_is_written_over_or_where_no_document_can_be() {
        let site = TestSite::of(&[
            ("content/blog/a-post/index.md", "A post."),
            ("content/notes/Loose/A_note.md", "A note."),
        ]);
        let post = |title| create_post(site.root(), Stream::Blog, &answers(title));
        let error = post("A post").unwrap_err().to_string();
        assert!(error.starts_with("File already exists: "), "{error}");
        assert_eq!(site.read("content/blog/a-post/index.md"), "A post.");
        // Nothing is left of these in an address.
        for title in ["", "???"] {
            assert!(post(title).is_err(), "{title}");
        }
        assert!(!site.has("content/blog/index.md"));

        let folder = ["Loose".to_string()];
        assert!(create_note(site.root(), &folder, "A note").is_err());
        assert_eq!(site.read("content/notes/Loose/A_note.md"), "A note.");
        assert!(!site.has("content/notes/Loose/index.md"));
    }
}
