//! What the site reads from its Git repository.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::Context as _;
use chrono::{DateTime, Utc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadCommit {
    pub id: String,
    pub time: DateTime<Utc>,
}

/// When a file was committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileDates {
    pub first_commit: DateTime<Utc>,
    pub last_commit: DateTime<Utc>,
}

/// The commit at `HEAD`, whose time dates the site: two builds of one commit are then
/// identical. `None` if `root` isn't in a repository with a commit, or there's no Git.
pub fn head(root: &Path) -> Option<HeadCommit> {
    let output = git(root, ["log", "-1", "--format=%H %cI"]).ok()?;
    let (id, time) = output.trim().split_once(' ')?;
    Some(HeadCommit {
        id: id.to_string(),
        time: date(time).ok()?,
    })
}

/// When `file`, given from `root`, was first and last committed as of `commit`, following it
/// through renames. `None` if it never was. A single `git log` over all files is quicker, but gets
/// the first commit of renamed files wrong.
pub fn file_dates(root: &Path, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>> {
    let log = ["log", "--format=%cI", "--follow", commit, "--"].map(OsStr::new);
    let output = git(root, log.into_iter().chain([file.as_os_str()]))?;
    // Newest first.
    let dates: Vec<_> = output.lines().map(date).collect::<Result<_, _>>()?;
    let dates = dates.first().zip(dates.last());
    Ok(dates.map(|(last, first)| FileDates {
        first_commit: *first,
        last_commit: *last,
    }))
}

/// The file that gets a line whenever another commit is checked out, if `root` is in a
/// repository that has one.
pub fn head_log(root: &Path) -> Option<PathBuf> {
    let output = git(root, ["rev-parse", "--git-path", "logs/HEAD"]).ok()?;
    root.join(output.trim_end_matches('\n')).canonicalize().ok()
}

// --- Private implementation details ---

/// What a Git command prints.
fn git(root: &Path, args: impl IntoIterator<Item: AsRef<OsStr>>) -> anyhow::Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .context("Git can't be started")?;
    if !output.status.success() {
        // On one line, like every other error of the site.
        let error = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("Git failed: {}", error.trim().replace('\n', " "));
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn date(text: &str) -> anyhow::Result<DateTime<Utc>> {
    let date = DateTime::parse_from_rfc3339(text.trim());
    let date = date.with_context(|| format!("Git gave {text:?} as a date"))?;
    Ok(date.to_utc())
}

#[cfg(test)]
mod tests {
    use paxsite_testing::{TestDir, git_at};

    use super::*;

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
        let dates = |file: &str, commit: usize| {
            file_dates(root, Path::new(file), &commits[commit]).unwrap()
        };
        assert_eq!(dates("new.md", 0), None);
        let before = dates("old.md", 0).unwrap();
        assert_eq!(before.last_commit, before.first_commit);
        let dates = dates("new.md", 1).unwrap();
        assert_eq!(dates.first_commit.to_rfc3339(), "2025-01-01T00:00:00+00:00");
        assert_eq!(dates.last_commit.to_rfc3339(), "2025-01-02T00:00:00+00:00");
    }

    #[test]
    fn a_failure_is_not_taken_for_a_file_without_commits() {
        let dir = TestDir::new("git");
        let root = dir.path();
        let dates = |commit: &str| file_dates(root, Path::new("new.md"), commit);
        let error = dates("HEAD").unwrap_err().to_string();
        assert!(error.contains("not a git repository"), "{error}");

        let time = "2025-01-01T00:00:00Z";
        git_at(root, time, &["init", "-q"]);
        let commit = ["commit", "-q", "--allow-empty", "-m", "test"];
        git_at(root, time, &commit);
        std::fs::write(root.join("new.md"), "").unwrap();
        assert_eq!(dates("HEAD").unwrap(), None);
        // As when an object is damaged or was never fetched.
        let error = dates(&"0".repeat(40)).unwrap_err().to_string();
        assert!(error.starts_with("Git failed: fatal: "), "{error}");
        assert_eq!(error.lines().count(), 1);
    }
}
