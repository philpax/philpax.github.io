//! What the site reads from its Git repository.

use std::{path::Path, process::Command};

use chrono::{DateTime, Utc};

/// When the commit at `HEAD` was made, which dates the site: two builds of one commit are
/// then identical. `None` if `root` isn't in a repository with a commit, or there's no Git.
pub fn head_date(root: &Path) -> Option<DateTime<Utc>> {
    let output = Command::new("git")
        .args(["log", "-1", "--format=%cI"])
        .current_dir(root)
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let date = String::from_utf8(output.stdout).ok()?;
    DateTime::parse_from_rfc3339(date.trim())
        .ok()
        .map(|date| date.to_utc())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    #[test]
    fn head_date_is_the_commit_time() {
        let dir = TestDir::new("git");
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args([
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(dir.path())
                .env("GIT_COMMITTER_DATE", "2025-01-02T03:04:05+02:00")
                .env("GIT_CEILING_DIRECTORIES", dir.path().parent().unwrap())
                .status()
                .unwrap();
            assert!(status.success(), "{args:?}");
        };
        git(&["init", "-q"]);
        assert_eq!(head_date(dir.path()), None);
        git(&["commit", "-q", "--allow-empty", "-m", "test"]);
        assert_eq!(
            head_date(dir.path()).unwrap().to_rfc3339(),
            "2025-01-02T01:04:05+00:00"
        );
    }
}
