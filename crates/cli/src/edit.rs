use std::path::{Path, PathBuf};

use anyhow::Context;
use inquire::Text;
use paxsite_content::notes::{note_folder, note_path};

use crate::{
    content::{Content, Document},
    notes::{ensure_note_folder_indices, select_note_folder},
    prompts::{self, PostAnswers},
    util::{edit_frontmatter, open_in_editor},
};

pub(crate) async fn edit_content(root: &Path) -> anyhow::Result<()> {
    let content = Content::read(root).await?;
    if content.documents.is_empty() {
        println!("No content found.");
        return Ok(());
    }

    let documents = content.documents.iter();
    let documents = documents.map(|document| (document.label(), document));
    let document = prompts::select("Select content to edit:", documents.collect())?;

    enum Action {
        Open,
        EditMetadata,
        Rename,
    }
    let mut actions = vec![("Open in editor", Action::Open)];
    if !document.is_note() {
        actions.push(("Edit metadata", Action::EditMetadata));
    } else if !document.location.is_section_page() {
        // The page of all notes has nowhere else to go.
        actions.push(("Rename/move", Action::Rename));
    }
    match prompts::select("What would you like to do?", actions)? {
        Action::Open => open_in_editor(&root.join(&document.path)),
        Action::EditMetadata => edit_metadata(root, &content, document),
        Action::Rename => rename_note(root, &content, document),
    }
}

// --- Private implementation details ---

fn edit_metadata(root: &Path, content: &Content, post: &Document) -> anyhow::Result<()> {
    let metadata = &post.parsed.metadata;
    let answers = PostAnswers::ask(&content.tags, Some(metadata))?;
    edit_frontmatter(&root.join(&post.path), |post| {
        answers.write(post, Some(metadata))
    })?;
    println!("Updated {}", post.path.display());

    Ok(())
}

fn rename_note(root: &Path, content: &Content, note: &Document) -> anyhow::Result<()> {
    let names = note.location.display_path.split_last();
    let (title, folder) = names.context("the note has no name")?;
    let title = Text::new("Title:").with_default(title).prompt()?;
    let section = note.location.section.context("the note is in no section")?;
    let mut to = select_note_folder(content, section, folder)?;
    to.push(title);
    match move_note(root, note, &to)? {
        Some(Move { from, to }) => println!("Moved {} -> {}", from.display(), to.display()),
        None => println!("No changes made."),
    }
    Ok(())
}

/// The old path and the new one of a file or a directory, from the site root.
#[derive(Debug, PartialEq, Eq)]
struct Move {
    from: PathBuf,
    to: PathBuf,
}

/// Moves a note to where it is shown as `to`. The page of a folder takes the folder along, with
/// everything in it. Folders that this leaves empty are removed. `None` if the note is there
/// already.
fn move_note(root: &Path, note: &Document, to: &[String]) -> anyhow::Result<Option<Move>> {
    let section = note.location.section.context("the note is in no section")?;
    let (old, new) = match note.is_folder_page() {
        true => {
            let folder = note.path.parent().context("the note is in no folder")?;
            (folder, note_folder(section, to)?)
        }
        false => (note.path.as_path(), note_path(section, to)?),
    };
    if new == old || to == note.location.display_path {
        return Ok(None);
    }
    if root.join(&new).exists() {
        anyhow::bail!("File already exists: {}", root.join(&new).display());
    }
    anyhow::ensure!(!new.starts_with(old), "a folder can't be moved into itself");

    ensure_note_folder_indices(root, section, &to[..to.len() - 1])?;
    std::fs::rename(root.join(old), root.join(&new))?;

    let all = note_folder(section, &[])?;
    for directory in old.ancestors().skip(1).take_while(|above| *above != all) {
        let directory = root.join(directory);
        if std::fs::read_dir(&directory)?.next().is_some() {
            break;
        }
        std::fs::remove_dir(directory)?;
    }
    Ok(Some(Move {
        from: old.to_path_buf(),
        to: new,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_site::TestSite;

    fn site() -> TestSite {
        TestSite::of(&[
            ("content/notes/index.md", "Notes."),
            ("content/notes/AI/index.md", "AI."),
            ("content/notes/AI/Large_models.md", "Models."),
            ("content/notes/AI/picture.png", "A picture."),
            ("content/notes/Loose/Note.md", "Loose."),
        ])
    }

    async fn move_to(site: &TestSite, path: &str, to: &str) -> anyhow::Result<Option<Move>> {
        let content = Content::read(site.root()).await.unwrap();
        let mut notes = content.notes();
        let note = notes.find(|note| note.path == Path::new(path)).unwrap();
        let to: Vec<_> = to.split('/').map(String::from).collect();
        move_note(site.root(), note, &to)
    }

    #[tokio::test]
    async fn a_note_that_keeps_its_name_stays() {
        let site = site();
        let content = Content::read(site.root()).await.unwrap();
        for note in content
            .notes()
            .filter(|note| !note.location.is_section_page())
        {
            let to = &note.location.display_path;
            assert_eq!(move_note(site.root(), note, to).unwrap(), None);
            assert!(site.root().join(&note.path).exists());
        }
    }

    #[tokio::test]
    async fn a_note_moves_and_leaves_no_empty_folder() {
        let site = site();
        let moved = move_to(&site, "content/notes/Loose/Note.md", "New folder/A note")
            .await
            .unwrap();
        let to = "content/notes/New_folder/A_note.md";
        assert_eq!(
            moved,
            Some(Move {
                from: "content/notes/Loose/Note.md".into(),
                to: to.into(),
            })
        );
        assert_eq!(site.read(to), "Loose.");
        assert!(site.has("content/notes/New_folder/index.md"));
        assert!(!site.has("content/notes/Loose"));
    }

    #[tokio::test]
    async fn the_page_of_a_folder_moves_with_its_folder() {
        let site = site();
        let page = "content/notes/AI/index.md";
        assert!(move_to(&site, page, "AI/Deeper/AI").await.is_err());
        assert!(site.has(page) && !site.has("content/notes/AI/Deeper"));

        move_to(&site, page, "Subjects/Machine learning")
            .await
            .unwrap();
        let folder = "content/notes/Subjects/Machine_learning";
        assert_eq!(site.read(&format!("{folder}/index.md")), "AI.");
        assert_eq!(site.read(&format!("{folder}/Large_models.md")), "Models.");
        assert!(site.has(&format!("{folder}/picture.png")));
        assert!(!site.has("content/notes/AI"));
    }

    #[tokio::test]
    async fn a_note_does_not_replace_another() {
        let site = site();
        let error = move_to(&site, "content/notes/Loose/Note.md", "AI/Large models")
            .await
            .unwrap_err();
        assert!(error.to_string().starts_with("File already exists: "));
        assert_eq!(site.read("content/notes/AI/Large_models.md"), "Models.");
        assert!(
            move_to(&site, "content/notes/Loose/Note.md", "AI/index")
                .await
                .is_err()
        );
        assert_eq!(site.read("content/notes/AI/index.md"), "AI.");
    }
}
