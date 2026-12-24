//! Interactive notes-folder navigation and index-file maintenance, shared by the
//! create and edit flows. Folders go by the names that they are shown with.

use std::{collections::BTreeSet, path::Path};

use inquire::{Select, Text};
use paxsite_content::{INDEX_FILENAME, note_folder};

use crate::content::Content;

/// Interactively navigates the folders of notes from `initial`, allowing the user to select an
/// existing folder or create new ones.
pub(crate) fn select_note_folder(
    content: &Content,
    initial: &[String],
) -> anyhow::Result<Vec<String>> {
    const PLACE_HERE: &str = ">> Place note here <<";
    const CREATE_NEW: &str = ">> Create new folder <<";
    const GO_BACK: &str = ">> Go back <<";

    let mut folder = initial.to_vec();
    loop {
        let mut options = vec![PLACE_HERE.to_string()];
        options.extend(
            subfolders(content, &folder)
                .iter()
                .map(|name| format!("{name}/")),
        );
        options.push(CREATE_NEW.to_string());
        if !folder.is_empty() {
            options.push(GO_BACK.to_string());
        }

        let prompt = match folder.is_empty() {
            true => "Folder:".to_string(),
            false => format!("Folder ({}):", folder.join("/")),
        };
        let selection = Select::new(&prompt, options).prompt()?;

        if selection == PLACE_HERE {
            return Ok(folder);
        } else if selection == CREATE_NEW {
            let name = Text::new("New folder name:").prompt()?;
            if name.is_empty() {
                continue;
            }
            // The new folder is empty, so the user can place the note in it or create further
            // subfolders.
            folder.push(name);
            if let Err(error) = note_folder(&folder) {
                println!("{error}");
                folder.pop();
            }
        } else if selection == GO_BACK {
            folder.pop();
        } else {
            folder.push(selection.trim_end_matches('/').to_string());
        }
    }
}

/// Ensures that a folder of notes and those it is in each have an `index.md`.
/// Creates one with a default template for any folder that's missing it.
pub(crate) fn ensure_note_folder_indices(root: &Path, folder: &[String]) -> anyhow::Result<()> {
    for depth in 1..=folder.len() {
        let directory = root.join(note_folder(&folder[..depth])?);
        let index = directory.join(INDEX_FILENAME);
        if !index.exists() {
            let content = format!("{} notes.\n\n<!-- more -->\n", folder[depth - 1]);
            std::fs::create_dir_all(&directory)?;
            std::fs::write(&index, content)?;
            println!("Created {}", index.display());
        }
    }
    Ok(())
}

// --- Private implementation details ---

/// The names of the folders in a folder of notes.
fn subfolders<'a>(content: &'a Content, folder: &[String]) -> BTreeSet<&'a str> {
    let folders = content.notes().map(|note| note.folder());
    let inside = folders.filter_map(|other| other.strip_prefix(folder)?.first());
    inside.map(String::as_str).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_site::TestSite;

    fn names(path: &str) -> Vec<String> {
        path.split('/').map(String::from).collect()
    }

    #[test]
    fn folder_indices_use_plain_markdown_and_preserve_existing_content() {
        let original = "Existing introduction.\n\n<!-- more -->\n\nExisting body.\n";
        let site = TestSite::of(&[("content/notes/Projects/index.md", original)]);
        let folder = names("Projects/New Ideas/Nested");
        for folder in [&folder[..], &folder[..], &[]] {
            ensure_note_folder_indices(site.root(), folder).unwrap();
        }
        assert_eq!(site.read("content/notes/Projects/index.md"), original);
        assert_eq!(
            site.read("content/notes/Projects/New_Ideas/index.md"),
            "New Ideas notes.\n\n<!-- more -->\n"
        );
        assert_eq!(
            site.read("content/notes/Projects/New_Ideas/Nested/index.md"),
            "Nested notes.\n\n<!-- more -->\n"
        );
        assert!(!site.has("content/notes/index.md"));
    }

    #[test]
    fn subfolders_are_those_that_hold_notes() {
        let site = TestSite::of(&[
            ("content/notes/index.md", "Notes."),
            ("content/notes/Plain.md", "A note."),
            ("content/notes/Projects/Big_ideas/One.md", "One."),
            ("content/notes/Projects/Zeta/index.md", "Zeta."),
            ("content/notes/AI/Deep/Down/Note.md", "Down there."),
        ]);
        let content = Content::read(site.root()).unwrap();
        let of =
            |folder: &[String]| -> Vec<_> { subfolders(&content, folder).into_iter().collect() };
        assert_eq!(of(&[]), ["AI", "Projects"]);
        assert_eq!(of(&names("Projects")), ["Big ideas", "Zeta"]);
        assert_eq!(of(&names("AI")), ["Deep"]);
        assert_eq!(of(&names("Projects/Zeta")), [""; 0]);
        assert_eq!(of(&names("Gone")), [""; 0]);
    }
}
