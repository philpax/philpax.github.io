//! Builds the site in `tests/fixture/` with the real binary, in a temporary repository.

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU32, Ordering},
};

/// What the fixture takes from the site itself, from the site root. Mostly too large to
/// have twice.
const SHARED: &[&str] = &[
    "assets/source/fonts",
    "assets/source/icon.png",
    "assets/styles/site/tokens.css",
    "assets/source/eglantine/figures/abeille.png",
    "assets/source/eglantine/src",
];

/// A copy of the fixture, removed when dropped. Its files were committed on 2025-01-10, and
/// one of them changed on 2025-02-20.
pub struct FixtureSite {
    directory: PathBuf,
}

impl FixtureSite {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let directory = std::env::temp_dir().join(format!(
            "paxsite-fixture-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&directory);
        let site = Self { directory };
        let repository = Path::new(env!("CARGO_MANIFEST_DIR"));
        copy(&repository.join("tests/fixture"), &site.root());
        for path in SHARED {
            copy(&repository.join(path), &site.root().join(path));
        }

        site.git(&["init", "-q"], "2025-01-10T10:00:00Z");
        site.commit("2025-01-10T10:00:00Z");
        let engine = site.root().join("content/notes/Projects/Engine.md");
        let text = std::fs::read_to_string(&engine).unwrap();
        std::fs::write(&engine, format!("{text}\nAn addition.\n")).unwrap();
        site.commit("2025-02-20T10:00:00Z");
        site
    }

    pub fn root(&self) -> PathBuf {
        self.directory.join("site")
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
        let out = self.directory.join(name);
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
        self.git(&["add", "-A"], date);
        self.git(&["commit", "-q", "-m", "Fixture"], date);
    }

    fn git(&self, args: &[&str], date: &str) {
        let status = Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(self.root())
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
}

impl Drop for FixtureSite {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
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

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(from, to).unwrap();
    }
}
