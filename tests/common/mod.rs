//! Builds the site in `tests/fixture/` with the real binary, in a temporary repository.

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

use paxsite_testing::{TestDir, copy_fixture, git, git_at};

/// A copy of the fixture, removed when dropped. Its files were committed on 2025-01-10, and
/// one of them changed on 2025-02-20.
pub struct FixtureSite {
    directory: TestDir,
}

impl FixtureSite {
    pub fn new() -> Self {
        let directory = TestDir::new("fixture");
        let site = Self { directory };
        copy_fixture(&site.root());

        git(&site.root(), &["init", "-q"]);
        site.commit("2025-01-10T10:00:00Z");
        let engine = site.root().join("content/notes/Projects/Engine.md");
        let text = std::fs::read_to_string(&engine).unwrap();
        std::fs::write(&engine, format!("{text}\nAn addition.\n")).unwrap();
        site.commit("2025-02-20T10:00:00Z");
        site
    }

    pub fn root(&self) -> PathBuf {
        self.directory.path().join("site")
    }

    /// Runs the binary in the site's root, without a network.
    pub fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_paxsite"))
            .args(args)
            .env("ALL_PROXY", "http://127.0.0.1:1")
            .env("HTTPS_PROXY", "http://127.0.0.1:1")
            .env_remove("NO_PROXY")
            .current_dir(self.root())
            .output()
            .unwrap()
    }

    /// Builds into the directory of this name beside the site, which it returns.
    pub fn build(&self, name: &str, args: &[&str]) -> PathBuf {
        let out = self.directory.path().join(name);
        let args = [&["build", "--out", out.to_str().unwrap()], args].concat();
        let output = self.run(&args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        out
    }

    pub fn commit(&self, date: &str) {
        git_at(&self.root(), date, &["add", "-A"]);
        git_at(&self.root(), date, &["commit", "-q", "-m", "Fixture"]);
    }
}

/// Every file under `directory`, as sorted paths from it.
pub fn files(directory: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let relative = path.strip_prefix(directory).unwrap();
                files.push(relative.to_str().unwrap().to_string());
            }
        }
    }
    files.sort();
    files
}
