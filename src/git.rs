//! What the site reads from its Git repository.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use chrono::{DateTime, Utc};

use crate::site::HeadCommit;

/// When a file was committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileDates {
    pub first_commit: DateTime<Utc>,
    pub last_commit: DateTime<Utc>,
}

/// The commit at `HEAD`, whose time dates the site: two builds of one commit are then
/// identical. `None` if `root` isn't in a repository with a commit, or there's no Git.
pub fn head(root: &Path) -> Option<HeadCommit> {
    let output = git(root, &["log", "-1", "--format=%H %cI"])?;
    let (id, time) = output.trim().split_once(' ')?;
    Some(HeadCommit {
        id: id.to_string(),
        time: date(time)?,
    })
}

/// When `file`, given from `root`, was first and last committed as of `commit`, following it
/// through renames. `None` if it never was. A single `git log` over all files is quicker, but gets
/// the first commit of renamed files wrong.
pub fn file_dates(root: &Path, file: &Path, commit: &str) -> Option<FileDates> {
    let file = file.to_str()?;
    let output = git(
        root,
        &["log", "--format=%cI", "--follow", commit, "--", file],
    )?;
    // Newest first.
    let dates: Vec<_> = output.lines().filter_map(date).collect();
    Some(FileDates {
        first_commit: *dates.last()?,
        last_commit: *dates.first()?,
    })
}

/// The file that gets a line whenever another commit is checked out, if `root` is in a
/// repository that has one.
pub fn head_log(root: &Path) -> Option<PathBuf> {
    let output = git(root, &["rev-parse", "--git-path", "logs/HEAD"])?;
    root.join(output.trim_end_matches('\n')).canonicalize().ok()
}

// --- Private implementation details ---

/// What a Git command prints, if it succeeds.
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    String::from_utf8(output.stdout).ok()
}

fn date(text: &str) -> Option<DateTime<Utc>> {
    let date = DateTime::parse_from_rfc3339(text.trim()).ok()?;
    Some(date.to_utc())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    /// Runs Git in `root` at the given time.
    fn git_at(root: &Path, date: &str, args: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(root)
            .env("GIT_COMMITTER_DATE", date)
            .env("GIT_CEILING_DIRECTORIES", root.parent().unwrap())
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    }

    #[test]
    fn head_is_the_newest_commit() {
        let dir = TestDir::new("git");
        let first = "2025-01-02T03:04:05+02:00";
        git_at(dir.path(), first, &["init", "-q"]);
        assert_eq!(head(dir.path()), None);
        git_at(
            dir.path(),
            first,
            &["commit", "-q", "--allow-empty", "-m", "test"],
        );
        let head = head(dir.path()).unwrap();
        assert_eq!(head.time.to_rfc3339(), "2025-01-02T01:04:05+00:00");
        assert_eq!(head.id.len(), 40);
    }

    #[test]
    fn file_dates_follow_renames() {
        let dir = TestDir::new("git");
        let root = dir.path();
        let text = "Long enough to be recognised after it has been renamed.\n".repeat(5);
        std::fs::write(root.join("old.md"), &text).unwrap();
        git_at(root, "2025-01-01T00:00:00Z", &["init", "-q"]);
        assert!(file_dates(root, Path::new("old.md"), "HEAD").is_none());
        let mut commits = Vec::new();
        for (day, change) in [
            (1, &["add", "old.md"][..]),
            (2, &["mv", "old.md", "new.md"]),
        ] {
            let date = format!("2025-01-0{day}T00:00:00Z");
            git_at(root, &date, change);
            git_at(root, &date, &["commit", "-q", "-m", "test"]);
            commits.push(head(root).unwrap().id);
        }
        let dates = |file: &str, commit: usize| file_dates(root, Path::new(file), &commits[commit]);
        assert_eq!(dates("new.md", 0), None);
        let before = dates("old.md", 0).unwrap();
        assert_eq!(before.last_commit, before.first_commit);
        let dates = dates("new.md", 1).unwrap();
        assert_eq!(dates.first_commit.to_rfc3339(), "2025-01-01T00:00:00+00:00");
        assert_eq!(dates.last_commit.to_rfc3339(), "2025-01-02T00:00:00+00:00");
    }
}
