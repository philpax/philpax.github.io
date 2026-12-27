//! Queries that read files, on a disk.

use std::sync::Arc;

use paxsite_testing::TestDir;

use crate::{Cx, Engine, EntryKind, Event, Limits, LocalDisk, files, query, sha256};
use parking_lot::Mutex;

/// The length of the text of every file in the directory "in".
#[query]
async fn lengths(cx: &Cx) -> Vec<usize> {
    let entries = cx.get(files::folder("in")).await;
    let Ok(entries) = &*entries else {
        return vec![];
    };
    let paths = entries.keys().map(|name| files::text(format!("in/{name}")));
    let texts = cx.all(paths).await;
    let length = |text: Arc<Result<String, _>>| text.as_ref().as_ref().map_or(0, String::len);
    texts.into_iter().map(length).collect()
}

struct Reader {
    directory: TestDir,
    engine: Engine,
    ran: Arc<Mutex<Vec<String>>>,
}

impl Reader {
    fn new() -> Self {
        let directory = TestDir::new("reading");
        std::fs::create_dir(directory.path().join("root")).unwrap();
        let ran = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&ran);
        let disk = LocalDisk {
            root: directory.path().join("root"),
        };
        let cache = directory.path().join("cache");
        let hook = move |event: Event| {
            if let Event::Starts { query } = event {
                let words = [vec![query.about().name.to_string()], query.arguments()];
                log.lock().push(words.concat().join(" "));
            }
        };
        let engine = Engine::new(Arc::new(disk), cache, (), Limits::all_cores()).with_hook(hook);
        Self {
            directory,
            engine,
            ran,
        }
    }

    fn write(&self, path: &str, contents: &str) {
        let file = self.directory.path().join("root").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, contents).unwrap();
    }

    async fn lengths(&self) -> Vec<usize> {
        self.engine.get(lengths()).await.unwrap().to_vec()
    }

    fn ran(&self) -> Vec<String> {
        let mut ran = std::mem::take(&mut *self.ran.lock());
        ran.sort();
        ran
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_runs_what_read_the_path() {
    let reader = Reader::new();
    assert_eq!(reader.lengths().await, [0; 0]);
    // The directory wasn't there when it was read.
    reader.write("in/a", "one");
    reader.write("in/b", "three");
    reader.engine.changed(["in".into()]);
    assert_eq!(reader.lengths().await, [3, 5]);
    reader.ran();

    reader.write("in/a", "four");
    reader.engine.changed(["in/a".into()]);
    assert_eq!(reader.lengths().await, [4, 5]);
    // The directory is listed again, since the file could have come or gone.
    assert_eq!(reader.ran(), ["folder \"in\"", "lengths", "text \"in/a\""]);

    reader.engine.changed(["in/a".into(), "elsewhere".into()]);
    assert_eq!(reader.lengths().await, [4, 5]);
    assert_eq!(reader.ran(), ["folder \"in\"", "text \"in/a\""]);

    std::fs::remove_dir_all(reader.directory.path().join("root/in")).unwrap();
    reader.engine.changed(["in".into()]);
    assert_eq!(reader.lengths().await, [0; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_say_what_is_wrong_with_a_file() {
    let reader = Reader::new();
    reader.write("a/b", "");
    std::fs::write(reader.directory.path().join("root/bytes"), [0xff]).unwrap();
    let engine = &reader.engine;
    for (path, error) in [
        ("none", "there is no such file"),
        ("a/b/c", "there is no such file"),
        ("bytes", "the file is not UTF-8 text"),
    ] {
        let text = engine.get(files::text(path)).await.unwrap();
        assert_eq!(
            text.as_ref().as_ref().unwrap_err().to_string(),
            error,
            "{path}"
        );
    }
    let text = engine.get(files::text("a")).await.unwrap();
    let error = text.as_ref().as_ref().unwrap_err();
    assert!(!error.is_missing && error.to_string().starts_with("it can't be read: "));
    let none = engine.get(files::folder("none")).await.unwrap();
    let error = none.as_ref().as_ref().unwrap_err();
    assert!(error.is_missing && error.to_string() == "there is no such directory");
    let entries = engine.get(files::folder("a")).await.unwrap();
    let entries: Vec<_> = entries.as_ref().as_ref().unwrap().iter().collect();
    assert_eq!(entries, [(&"b".to_string(), &EntryKind::File)]);
}

/// A hash is kept for the next run, and used for as long as the file looks the same, unless it is
/// reported as changed.
#[tokio::test(flavor = "multi_thread")]
async fn hashes_are_remembered_until_the_file_changes() {
    let reader = Reader::new();
    reader.write("a", "one");
    reader.write("b", "two");
    let hash =
        async |engine: &Engine, path: &str| engine.get(files::file_hash(path)).await.unwrap();
    assert_eq!(*hash(&reader.engine, "a").await, Ok(sha256(b"one")));
    assert_eq!(*hash(&reader.engine, "b").await, Ok(sha256(b"two")));
    assert!(hash(&reader.engine, "c").await.is_err());
    reader.engine.save().unwrap();

    // Wrong ones can only come from there.
    let saved = reader.directory.path().join("cache/hashes.json");
    let json = std::fs::read_to_string(&saved).unwrap();
    let wrong = json.replace(&sha256(b"one"), "remembered a");
    let wrong = wrong.replace(&sha256(b"two"), "remembered b");
    std::fs::write(&saved, wrong).unwrap();
    let disk = LocalDisk {
        root: reader.directory.path().join("root"),
    };
    let cache = reader.directory.path().join("cache");
    let next = Engine::new(Arc::new(disk), cache, (), Limits::all_cores());
    assert_eq!(*hash(&next, "a").await, Ok("remembered a".to_string()));
    // Nothing about it looks different.
    next.changed(["a".into()]);
    assert_eq!(*hash(&next, "a").await, Ok(sha256(b"one")));
    reader.write("b", "other");
    assert_eq!(*hash(&next, "b").await, Ok(sha256(b"other")));

    // Only the files that this run has asked for are saved.
    next.save().unwrap();
    let json = std::fs::read_to_string(&saved).unwrap();
    assert!(!json.contains("remembered") && json.contains(&sha256(b"other")));
}
