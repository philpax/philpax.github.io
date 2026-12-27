//! What the tests of several crates need: temporary directories, repositories to put in them, and
//! the small site in `tests/fixture/`. Only ever a dev-dependency, and it knows none of the others.

mod test_dir;

use std::{
    path::{Path, PathBuf},
    process::Command,
};

pub use test_dir::TestDir;

/// Copies a file, or a directory with everything in it, and makes the directories it goes in.
pub fn copy(from: &Path, to: &Path) {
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

/// Runs Git in a directory, as nobody in particular and without the user's hooks.
pub fn git(directory: &Path, arguments: &[&str]) {
    run_git(directory, arguments, &[]);
}

/// Like [`git`], with a time for the commits that it makes, such as `2025-01-10T10:00:00Z`.
pub fn git_at(directory: &Path, time: &str, arguments: &[&str]) {
    let times = [("GIT_AUTHOR_DATE", time), ("GIT_COMMITTER_DATE", time)];
    run_git(directory, arguments, &times);
}

/// The parts of the fixture site: where each is on disk, and its path from the site root.
pub fn fixture() -> impl Iterator<Item = (PathBuf, &'static Path)> {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let own = (repository.join("tests/fixture"), Path::new(""));
    let shared = SHARED.iter().map(Path::new);
    std::iter::once(own).chain(shared.map(|path| (repository.join(path), path)))
}

/// The text of a file of the fixture site.
pub fn fixture_text(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    let mut parts = fixture();
    let file = parts.find_map(|(from, part)| {
        let file = from.join(path.strip_prefix(part).ok()?);
        file.is_file().then_some(file)
    });
    let file = file.unwrap_or_else(|| panic!("the fixture has no {path:?}"));
    std::fs::read_to_string(file).unwrap()
}

pub fn copy_fixture(root: &Path) {
    for (from, path) in fixture() {
        copy(&from, &root.join(path));
    }
}

// --- Private implementation details ---

fn run_git(directory: &Path, arguments: &[&str], environment: &[(&str, &str)]) {
    let status = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "commit.gpgsign=false"])
        .args(arguments)
        .current_dir(directory)
        // A directory without a repository isn't in one that happens to be above it.
        .env("GIT_CEILING_DIRECTORIES", directory.parent().unwrap())
        .envs(environment.iter().copied())
        .status()
        .unwrap();
    assert!(status.success(), "git {arguments:?}");
}

/// What the fixture takes from the site itself, since it is large or has to be the same.
const SHARED: [&str; 5] = [
    "assets/source/fonts",
    "assets/source/icon.png",
    "assets/source/eglantine/figures/abeille.png",
    "assets/source/eglantine/src",
    "assets/styles/tokens.css",
];
