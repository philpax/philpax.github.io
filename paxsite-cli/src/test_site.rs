//! A site on disk for one test, which is gone after it.

use std::path::Path;

use paxsite_testing::TestDir;

pub(crate) struct TestSite(TestDir);

impl TestSite {
    /// A site with the given files, by path from its root, and the directories that every site
    /// has.
    pub fn of(files: &[(&str, &str)]) -> Self {
        let site = Self(TestDir::new("cli"));
        for directory in ["blog", "updates", "notes"] {
            std::fs::create_dir_all(site.root().join("content").join(directory)).unwrap();
        }
        site.write("content/tags.toml", "");
        for (path, contents) in files {
            site.write(path, contents);
        }
        site
    }

    pub fn root(&self) -> &Path {
        self.0.path()
    }

    pub fn write(&self, path: &str, contents: &str) {
        let path = self.root().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    pub fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root().join(path)).unwrap()
    }

    pub fn has(&self, path: &str) -> bool {
        self.root().join(path).exists()
    }
}
