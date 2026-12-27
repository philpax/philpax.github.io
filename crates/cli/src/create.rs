use std::path::{Path, PathBuf};

use inquire::Text;
use paxsite_content::{
    CONFIG, FrontMatter, Kind, MORE_SEPARATOR, SectionId, notes::note_path, posts::post_path,
};

use crate::{
    content::{Content, read_tags},
    notes::{ensure_note_folder_indices, select_note_folder},
    prompts::{self, PostAnswers},
    util::{create_file, open_in_editor},
};

pub(crate) async fn create_content(root: &Path) -> anyhow::Result<()> {
    // Those with a noun are the ones that have documents to create.
    let sections = CONFIG.sections();
    let sections = sections.filter_map(|section| Some((section.noun?, section)));
    let section = prompts::select("What would you like to create?", sections.collect())?;
    let path = match section.kind {
        Kind::Posts => {
            let answers = PostAnswers::ask(&read_tags(root).await?, None)?;
            create_post(root, section, &answers)?
        }
        Kind::Notes => {
            let title = Text::new("Title:").prompt()?;
            let content = Content::read(root).await?;
            let folder = select_note_folder(&content, section, &[])?;
            create_note(root, section, &folder, &title)?
        }
        Kind::Tags | Kind::Page => {
            anyhow::bail!("nothing can be created in {}", section.name)
        }
    };
    open_in_editor(&path)
}

// --- Private implementation details ---

/// Creates a draft, and gives the path of its file.
fn create_post(root: &Path, section: SectionId, answers: &PostAnswers) -> anyhow::Result<PathBuf> {
    let mut post = FrontMatter::new(&format!(
        "\nIntroduction paragraph.\n\n{MORE_SEPARATOR}\n\nFull content here.\n"
    ));
    answers.write(&mut post, None)?;
    post.set_draft(true);
    let path = root.join(post_path(section, &answers.title)?);
    create_file(&path, &post.to_string())?;
    Ok(path)
}

fn create_note(
    root: &Path,
    section: SectionId,
    folder: &[String],
    title: &str,
) -> anyhow::Result<PathBuf> {
    let path = root.join(note_path(
        section,
        &[folder, &[title.to_string()]].concat(),
    )?);
    let text = format!("Description here.\n\n{MORE_SEPARATOR}\n\nContent here.\n");
    create_file(&path, &text)?;
    ensure_note_folder_indices(root, section, folder)?;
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

    #[tokio::test]
    async fn a_new_post_is_a_draft_with_the_answers() {
        let site = TestSite::of(&[]);
        let path = create_post(
            site.root(),
            SectionId::named("updates"),
            &answers("It's new!"),
        )
        .unwrap();
        let expected = "content/updates/its-new/index.md";
        assert_eq!(path, site.root().join(expected));
        assert_eq!(
            site.read(expected),
            "+++\ntitle = \"It's new!\"\nshort = \"Short.\"\ndatetime = 2025-02-02T00:00:00Z\n\
             draft = true\n\n[taxonomies]\ntags = [\"ai\"]\n+++\n\n\
             Introduction paragraph.\n\n<!-- more -->\n\nFull content here.\n"
        );
        let content = Content::read(site.root()).await.unwrap();
        assert_eq!(content.posts().count(), 1);
    }

    #[tokio::test]
    async fn a_new_note_is_in_folders_with_pages() {
        let site = TestSite::of(&[]);
        let folder = ["Projects".to_string(), "Big ideas".to_string()];
        create_note(site.root(), SectionId::named("notes"), &folder, "One more").unwrap();
        let content = Content::read(site.root()).await.unwrap();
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
        let post = |title| create_post(site.root(), SectionId::named("blog"), &answers(title));
        let error = post("A post").unwrap_err().to_string();
        assert!(error.starts_with("File already exists: "), "{error}");
        assert_eq!(site.read("content/blog/a-post/index.md"), "A post.");
        // Nothing is left of these in an address.
        for title in ["", "???"] {
            assert!(post(title).is_err(), "{title}");
        }
        assert!(!site.has("content/blog/index.md"));

        let folder = ["Loose".to_string()];
        assert!(create_note(site.root(), SectionId::named("notes"), &folder, "A note").is_err());
        assert_eq!(site.read("content/notes/Loose/A_note.md"), "A note.");
        assert!(!site.has("content/notes/Loose/index.md"));
    }
}
