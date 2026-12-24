//! Content editing flows (metadata edits, note rename/move).

use std::path::{Path, PathBuf};

use anyhow::Context;
use inquire::{Select, Text};
use paxsite_content::{Tag, note_folder, note_path, notes_dir};

use crate::{
    content::{Content, Document},
    notes::{ensure_note_folder_indices, select_note_folder},
    util::{edit_frontmatter, open_in_editor},
};

pub(crate) fn edit_content(root: &Path) -> anyhow::Result<()> {
    const OPEN: &str = "Open in editor";
    const METADATA: &str = "Edit metadata";
    const RENAME: &str = "Rename/move";

    let content = Content::read(root)?;
    if content.documents.is_empty() {
        println!("No content found.");
        return Ok(());
    }

    let labels = content.documents.iter().map(Document::label).collect();
    // Two can have the same label.
    let selected = Select::new("Select content to edit:", labels).raw_prompt()?;
    let document = &content.documents[selected.index];

    let mut actions = vec![OPEN];
    if !document.is_note() {
        actions.push(METADATA);
    } else if !document.location.id.is_empty() {
        // The page of all notes has nowhere else to go.
        actions.push(RENAME);
    }

    match Select::new("What would you like to do?", actions).prompt()? {
        OPEN => open_in_editor(&root.join(&document.path)),
        METADATA => edit_metadata(root, &content, document)?,
        RENAME => rename_note(root, &content, document)?,
        _ => unreachable!(),
    }

    Ok(())
}

fn edit_metadata(root: &Path, content: &Content, post: &Document) -> anyhow::Result<()> {
    let mut metadata = post.parsed.metadata.clone();

    let title = Text::new("Title:").with_default(&metadata.title).prompt()?;
    metadata.title = title;

    let short = Text::new("Short description:")
        .with_default(metadata.short.as_deref().unwrap_or(""))
        .prompt()?;
    metadata.short = if short.is_empty() { None } else { Some(short) };

    if let Some(dt) = metadata.datetime {
        let dt_str = dt.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let new_dt_str = Text::new("Date (YYYY-MM-DDTHH:MM:SSZ):")
            .with_default(&dt_str)
            .prompt()?;
        metadata.datetime = Some(
            chrono::DateTime::parse_from_rfc3339(&new_dt_str)
                .or_else(|_| {
                    chrono::NaiveDateTime::parse_from_str(&new_dt_str, "%Y-%m-%dT%H:%M:%S")
                        .map(|ndt| ndt.and_utc().fixed_offset())
                })
                .context("Invalid datetime format")?
                .with_timezone(&chrono::Utc),
        );
    }

    let existing_tags: Vec<Tag> = content.tags.descriptions.keys().cloned().collect();
    let current_tags: Vec<Tag> = metadata
        .taxonomies
        .as_ref()
        .map(|t| t.tags.clone())
        .unwrap_or_default();

    let defaults: Vec<bool> = existing_tags
        .iter()
        .map(|t| current_tags.contains(t))
        .collect();

    let mut selected_tags: Vec<Tag> = if !existing_tags.is_empty() {
        inquire::MultiSelect::new("Select tags:", existing_tags)
            .with_default(
                &defaults
                    .iter()
                    .enumerate()
                    .filter(|&(_, v)| *v)
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>(),
            )
            .prompt()?
    } else {
        vec![]
    };

    let additional = Text::new("Additional new tags (comma-separated):")
        .with_default("")
        .prompt()?;
    for tag in additional
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        if !selected_tags.contains(&tag.to_string()) {
            selected_tags.push(tag.to_string());
        }
    }

    edit_frontmatter(&root.join(&post.path), |post| {
        post.set_title(&metadata.title);
        post.set_short(metadata.short.as_deref());
        if let Some(datetime) = metadata.datetime {
            post.set_datetime(datetime);
        }
        match selected_tags == current_tags {
            true => Ok(()),
            false => post.set_tags(&selected_tags),
        }
    })?;
    println!("Updated {}", post.path.display());

    Ok(())
}

fn rename_note(root: &Path, content: &Content, note: &Document) -> anyhow::Result<()> {
    let names = note.location.display_path.split_last();
    let (title, folder) = names.context("the note has no name")?;
    let title = Text::new("Title:").with_default(title).prompt()?;
    let mut to = select_note_folder(content, folder)?;
    to.push(title);
    match move_note(root, note, &to)? {
        Some((from, to)) => println!("Moved {} -> {}", from.display(), to.display()),
        None => println!("No changes made."),
    }
    Ok(())
}

/// Moves a note to where it is shown as `to`, and gives the old path and the new one. The page
/// of a folder takes the folder along, with everything in it. `None` if it is there already.
fn move_note(
    root: &Path,
    note: &Document,
    to: &[String],
) -> anyhow::Result<Option<(PathBuf, PathBuf)>> {
    let (old, new) = match note.is_folder_page() {
        true => {
            let folder = note.path.parent().context("the note is in no folder")?;
            (folder, note_folder(to)?)
        }
        false => (note.path.as_path(), note_path(to)?),
    };
    if new == old || to == note.location.display_path {
        return Ok(None);
    }
    if root.join(&new).exists() {
        anyhow::bail!("File already exists: {}", root.join(&new).display());
    }
    anyhow::ensure!(!new.starts_with(old), "a folder can't be moved into itself");

    ensure_note_folder_indices(root, &to[..to.len() - 1])?;
    std::fs::rename(root.join(old), root.join(&new))?;

    // Clean up empty parent directories
    for directory in old
        .ancestors()
        .skip(1)
        .take_while(|above| *above != notes_dir())
    {
        let directory = root.join(directory);
        if std::fs::read_dir(&directory)?.next().is_some() {
            break;
        }
        std::fs::remove_dir(directory)?;
    }
    Ok(Some((old.to_path_buf(), new)))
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

    /// Moves the note at `path` to where it is shown as `to`.
    fn move_to(
        site: &TestSite,
        path: &str,
        to: &str,
    ) -> anyhow::Result<Option<(PathBuf, PathBuf)>> {
        let content = Content::read(site.root()).unwrap();
        let mut notes = content.notes();
        let note = notes.find(|note| note.path == Path::new(path)).unwrap();
        let to: Vec<_> = to.split('/').map(String::from).collect();
        move_note(site.root(), note, &to)
    }

    #[test]
    fn a_note_that_keeps_its_name_stays() {
        let site = site();
        let content = Content::read(site.root()).unwrap();
        for note in content.notes().filter(|note| !note.location.id.is_empty()) {
            let to = &note.location.display_path;
            assert_eq!(move_note(site.root(), note, to).unwrap(), None);
            assert!(site.root().join(&note.path).exists());
        }
    }

    #[test]
    fn a_note_moves_and_leaves_no_empty_folder() {
        let site = site();
        let moved = move_to(&site, "content/notes/Loose/Note.md", "New folder/A note").unwrap();
        let to = "content/notes/New_folder/A_note.md";
        assert_eq!(
            moved,
            Some(("content/notes/Loose/Note.md".into(), to.into()))
        );
        assert_eq!(site.read(to), "Loose.");
        assert!(site.has("content/notes/New_folder/index.md"));
        assert!(!site.has("content/notes/Loose"));
    }

    #[test]
    fn the_page_of_a_folder_moves_with_its_folder() {
        let site = site();
        let page = "content/notes/AI/index.md";
        assert!(move_to(&site, page, "AI/Deeper/AI").is_err());
        assert!(site.has(page) && !site.has("content/notes/AI/Deeper"));

        move_to(&site, page, "Subjects/Machine learning").unwrap();
        let folder = "content/notes/Subjects/Machine_learning";
        assert_eq!(site.read(&format!("{folder}/index.md")), "AI.");
        assert_eq!(site.read(&format!("{folder}/Large_models.md")), "Models.");
        assert!(site.has(&format!("{folder}/picture.png")));
        assert!(!site.has("content/notes/AI"));
    }

    #[test]
    fn a_note_does_not_replace_another() {
        let site = site();
        let error = move_to(&site, "content/notes/Loose/Note.md", "AI/Large models").unwrap_err();
        assert!(error.to_string().starts_with("File already exists: "));
        assert_eq!(site.read("content/notes/AI/Large_models.md"), "Models.");
        assert!(move_to(&site, "content/notes/Loose/Note.md", "AI/index").is_err());
        assert_eq!(site.read("content/notes/AI/index.md"), "AI.");
    }
}
