//! What the site says of its Git repository: when it was last changed, and when each file was.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use paxsite_engine::{Cx, Diagnostic, files, query};

use crate::context::settings;

/// The repository that a site is in. Tests have others than [`Git`].
pub trait Repository: Send + Sync + 'static {
    /// The commit that is checked out, if there is one.
    fn head(&self) -> Option<HeadCommit>;

    /// When a file was first and last committed as of a commit, if it ever was. Slow: it starts
    /// a process.
    fn dates(&self, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>>;
}

/// The Git repository that this directory is in, if it is in one.
pub struct Git(pub PathBuf);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadCommit {
    pub id: String,
    pub time: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileDates {
    pub first_commit: DateTime<Utc>,
    pub last_commit: DateTime<Utc>,
}

/// Stands for what `HEAD` leads to, as a path that has changed once another commit is checked out.
pub const HEAD: &str = ".git/HEAD";

/// The commit that is checked out, which dates the site.
#[query]
pub async fn head(cx: &Cx) -> Option<HeadCommit> {
    cx.depends_on(Path::new(HEAD));
    settings(cx).repository.head()
}

/// The date that the site gives as its own: that of the checked-out commit, if there is one.
pub async fn generation_date(cx: &Cx) -> DateTime<Utc> {
    let head = cx.get(head()).await;
    head.as_ref()
        .as_ref()
        .map_or(settings(cx).started, |head| head.time)
}

/// When a document was first and last committed. Both are when its file was last modified if it
/// never was.
#[query]
pub async fn dates(cx: &Cx, path: PathBuf) -> FileDates {
    match &*cx.get(git_dates(path.clone())).await {
        Ok(Some(dates)) => return *dates,
        Ok(None) => {}
        // Its page and its preview show the time of the file instead, which after a fresh
        // checkout is that of the checkout.
        Err(error) => {
            let error = format!("its dates can't be found out: {error}");
            cx.report(Diagnostic::error(&path, error));
        }
    }
    let modified = *cx.get(files::modified(path)).await;
    let modified = modified.unwrap_or(DateTime::UNIX_EPOCH);
    FileDates {
        first_commit: modified,
        last_commit: modified,
    }
}

/// The file that gets a line whenever another commit is checked out, if `root` is in a
/// repository that has one.
pub fn head_log(root: &Path) -> Option<PathBuf> {
    let output = git(root, ["rev-parse", "--git-path", "logs/HEAD"]).ok()?;
    root.join(output.trim_end_matches('\n')).canonicalize().ok()
}

impl Repository for Git {
    /// `None` also if there is no Git.
    fn head(&self) -> Option<HeadCommit> {
        let output = git(&self.0, ["log", "-1", "--format=%H %cI"]).ok()?;
        let (id, time) = output.trim().split_once(' ')?;
        Some(HeadCommit {
            id: id.to_string(),
            time: date(time).ok()?,
        })
    }

    /// Follows the file through renames. A single `git log` over all files is quicker, but gets the
    /// first commit of renamed files wrong.
    fn dates(&self, file: &Path, commit: &str) -> anyhow::Result<Option<FileDates>> {
        let log = ["log", "--format=%cI", "--follow", commit, "--"].map(OsStr::new);
        let output = git(&self.0, log.into_iter().chain([file.as_os_str()]))?;
        // Newest first.
        let dates: Vec<_> = output.lines().map(date).collect::<Result<_, _>>()?;
        let dates = dates.first().zip(dates.last());
        Ok(dates.map(|(last, first)| FileDates {
            first_commit: *first,
            last_commit: *last,
        }))
    }
}

// --- Private implementation details ---

/// When a file was first and last committed. An edit can't change that, so Git is only asked again
/// after a new commit.
#[query]
async fn git_dates(cx: &Cx, path: PathBuf) -> Result<Option<FileDates>, String> {
    // Git is asked about this commit, and not about `HEAD`, which can have moved since.
    let Some(commit) = Option::clone(&*cx.get(head()).await) else {
        return Ok(None);
    };
    let (repository, file) = (settings(cx).repository.clone(), path.clone());
    let dates = cx.blocking(move || repository.dates(&file, &commit.id));
    dates.await.map_err(|error| {
        // Only a failure depends on the file, so that saving it asks Git again.
        cx.depends_on(&path);
        format!("{error:#}")
    })
}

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
            commits.push(Git(root.into()).head().unwrap().id);
        }
        let dates = |file: &str, commit: usize| {
            Git(root.into())
                .dates(Path::new(file), &commits[commit])
                .unwrap()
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
        let dates = |commit: &str| Git(root.into()).dates(Path::new("new.md"), commit);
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
