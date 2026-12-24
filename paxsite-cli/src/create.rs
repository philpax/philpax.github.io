//! Content creation flows (blog posts, updates, notes).

use std::path::Path;

use chrono::NaiveTime;
use inquire::{Select, Text};
use paxsite_content::{FrontMatter, Stream, note_path, slugify};

use crate::{
    content::{Content, read_tags},
    notes::{ensure_note_folder_indices, select_note_folder},
    prompts,
    util::open_in_editor,
};

pub(crate) fn create_content(root: &Path) -> anyhow::Result<()> {
    const BLOG: &str = "Blog post";
    const UPDATE: &str = "Update";
    const NOTE: &str = "Note";

    let content_type =
        Select::new("What would you like to create?", vec![BLOG, UPDATE, NOTE]).prompt()?;

    match content_type {
        BLOG => create_post(root, Stream::Blog)?,
        UPDATE => create_post(root, Stream::Updates)?,
        NOTE => create_note(root)?,
        _ => unreachable!(),
    }

    Ok(())
}

fn create_post(root: &Path, stream: Stream) -> anyhow::Result<()> {
    let title = Text::new("Title:").prompt()?;
    let short = Text::new("Short description:").prompt()?;

    let today = chrono::Utc::now().date_naive().and_time(NaiveTime::MIN);
    let datetime = prompts::datetime(today.and_utc())?;
    let tags = prompts::tags(&read_tags(root)?, &[])?;

    let path = root.join(stream.post_path(&slugify(&title)));

    if path.exists() {
        anyhow::bail!("File already exists: {}", path.display());
    }

    std::fs::create_dir_all(path.parent().unwrap())?;

    let mut post =
        FrontMatter::new("\nIntroduction paragraph.\n\n<!-- more -->\n\nFull content here.\n");
    post.set_title(&title);
    post.set_short(Some(&short));
    post.set_datetime(datetime);
    post.set_draft(true);
    post.set_tags(&tags)?;
    std::fs::write(&path, post.to_string())?;

    println!("Created {}", path.display());
    open_in_editor(&path);

    Ok(())
}

fn create_note(root: &Path) -> anyhow::Result<()> {
    let title = Text::new("Title:").prompt()?;

    let folder = select_note_folder(&Content::read(root)?, &[])?;
    let path = root.join(note_path(&[&folder[..], &[title]].concat())?);

    if path.exists() {
        anyhow::bail!("File already exists: {}", path.display());
    }

    ensure_note_folder_indices(root, &folder)?;

    let file_content = "Description here.\n\n<!-- more -->\n\nContent here.\n";
    std::fs::write(&path, file_content)?;

    println!("Created {}", path.display());
    open_in_editor(&path);

    Ok(())
}
