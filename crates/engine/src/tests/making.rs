use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};

use paxsite_testing::TestDir;
use serde::Serialize;

use super::{Hold, hold};
use crate::{Artifact, Disk, Engine, Limits, LocalDisk, Make, Source, artifact_hash};

/// Engines for the same `dir` share a cache.
fn engine(dir: &TestDir) -> Engine {
    let root = dir.path().join("root");
    let disk = Arc::new(LocalDisk { root });
    Engine::new(disk, dir.path().join("cache"), (), Limits::all_cores())
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Makes a file look as if it was last used 40 days ago, if it is there.
fn age(path: &Path) {
    if let Ok(file) = std::fs::File::open(path) {
        file.set_modified(SystemTime::now() - 40 * DAY).unwrap();
    }
}

#[derive(Serialize, Debug)]
struct Shout {
    text: String,
    #[serde(skip)]
    runs: Arc<AtomicUsize>,
    #[serde(skip)]
    hold: Option<Hold>,
}

/// Compares only what is serialised, since that is what identifies the result.
impl PartialEq for Shout {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Make for Shout {
    const KIND: &'static str = "shout";
    const EXTENSION: &'static str = "txt";

    fn sources(&self) -> Vec<&Source> {
        vec![]
    }

    fn make(&self, _: &dyn Disk) -> anyhow::Result<Vec<u8>> {
        let run = self.runs.fetch_add(1, Ordering::SeqCst);
        if let Some(hold) = &self.hold {
            hold.wait();
        }
        anyhow::ensure!(self.text != "fails once" || run > 0, "the first time");
        assert!(self.text != "panics", "no shouting");
        Ok(self.text.to_uppercase().into_bytes())
    }
}

fn shout(text: &str, runs: &Arc<AtomicUsize>) -> Artifact {
    Artifact::new(Shout {
        text: text.to_string(),
        runs: Arc::clone(runs),
        hold: None,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_result_is_reused() {
    let dir = TestDir::new("making");
    let runs = Arc::default();
    let made = engine(&dir).make(shout("hello", &runs)).await.unwrap();
    assert_eq!(std::fs::read_to_string(&made.path).unwrap(), "HELLO");
    assert_eq!(made.hash, shout("hello", &runs).hash().unwrap());
    // Another engine, as after a restart.
    let again = engine(&dir).make(shout("hello", &runs)).await.unwrap();
    assert_eq!(again, made);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn changed_source_is_not_saved_under_the_old_key() {
    #[derive(Debug, PartialEq, Serialize)]
    struct Copy(Source);
    impl Make for Copy {
        const KIND: &'static str = "copy";
        const EXTENSION: &'static str = "txt";
        fn sources(&self) -> Vec<&Source> {
            vec![&self.0]
        }
        fn make(&self, disk: &dyn Disk) -> anyhow::Result<Vec<u8>> {
            self.0.read(disk)
        }
    }

    let dir = TestDir::new("making");
    let file = dir.path().join("root/a");
    std::fs::create_dir(file.parent().unwrap()).unwrap();
    let source = Source {
        path: "a".into(),
        // The SHA-256 of "before".
        hash: "6db7d803e74f1ffa7d8f5adc0bf95b3e15bf4c8373fffadf546227cc6c6742cb".into(),
    };
    let copy = Artifact::new(Copy(source.clone()));
    assert_eq!(copy.sources(), [&source]);
    let engine = engine(&dir);

    std::fs::write(&file, "after").unwrap();
    let error = engine.make(copy.clone()).await.unwrap_err();
    assert!(format!("{error:#}").contains("changed"), "{error:#}");
    std::fs::write(&file, "before").unwrap();
    let made = engine.make(copy).await.unwrap();
    assert_eq!(std::fs::read(made.path).unwrap(), b"before");
}

#[test]
fn each_input_changes_the_key() {
    /// Differs from [`Shout`] only in its kind, or not at all.
    #[derive(Serialize, PartialEq, Debug)]
    struct Other<const KIND: bool> {
        text: &'static str,
    }
    impl<const KIND: bool> Make for Other<KIND> {
        const KIND: &'static str = if KIND { "whisper" } else { "shout" };
        const EXTENSION: &'static str = "txt";
        fn sources(&self) -> Vec<&Source> {
            vec![]
        }
        fn make(&self, _: &dyn Disk) -> anyhow::Result<Vec<u8>> {
            unreachable!("only its hash is needed")
        }
    }
    let runs = Arc::default();
    let hashes = [
        shout("hello", &runs).hash().unwrap(),
        shout("hello!", &runs).hash().unwrap(),
        artifact_hash(&Other::<true> { text: "hello" }).unwrap(),
    ];
    for (i, hash) in hashes.iter().enumerate() {
        assert!(!hashes[..i].contains(hash));
    }
    let same = artifact_hash(&Other::<false> { text: "hello" }).unwrap();
    assert_eq!(hashes[0], same);
}

#[test]
fn artifacts_are_equal_if_their_types_and_values_are() {
    #[derive(Serialize, PartialEq, Debug)]
    struct Whisper {
        text: String,
    }
    impl Make for Whisper {
        const KIND: &'static str = "whisper";
        const EXTENSION: &'static str = "txt";
        fn sources(&self) -> Vec<&Source> {
            vec![]
        }
        fn make(&self, _: &dyn Disk) -> anyhow::Result<Vec<u8>> {
            unreachable!("it is only compared")
        }
    }
    let whisper = |text: &str| Artifact::new(Whisper { text: text.into() });
    let hello = whisper("hello");
    assert_eq!(hello, whisper("hello"));
    assert_eq!(hello, hello.clone());
    assert_ne!(hello, whisper("hello!"));
    assert_ne!(hello, shout("hello", &Arc::default()));
}

#[tokio::test(flavor = "multi_thread")]
async fn failure_is_retried() {
    let dir = TestDir::new("making");
    let engine = engine(&dir);
    let runs = Arc::default();
    let error = engine.make(shout("fails once", &runs)).await.unwrap_err();
    assert_eq!(error.to_string(), "the first time");
    let made = engine.make(shout("fails once", &runs)).await.unwrap();
    assert_eq!(std::fs::read_to_string(made.path).unwrap(), "FAILS ONCE");

    let error = engine.make(shout("panics", &runs)).await.unwrap_err();
    assert!(error.to_string().contains("no shouting"), "{error}");
}

/// Neither an edit nor losing the caller stops it, and whoever asks meanwhile joins it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn slow_work_survives_an_edit() {
    let dir = TestDir::new("making");
    let engine = engine(&dir);
    let (hold, holder) = hold();
    let runs = Arc::default();
    let make = Artifact::new(Shout {
        text: "slow".to_string(),
        runs: Arc::clone(&runs),
        hold: Some(hold),
    });
    let asked = {
        let engine = engine.clone();
        tokio::spawn(async move { engine.make(make).await })
    };
    holder.reached().await;
    engine.next_revision();
    asked.abort();
    assert!(asked.await.unwrap_err().is_cancelled());
    let again = {
        let (engine, make) = (engine.clone(), shout("slow", &runs));
        tokio::spawn(async move { engine.make(make).await })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;
    holder.release();
    let made = again.await.unwrap().unwrap();
    assert_eq!(std::fs::read_to_string(made.path).unwrap(), "SLOW");
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

/// An old file is asked for while pruning is under way. Either it is pruned first and made
/// again, or it is kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prune_leaves_what_is_being_asked_for() {
    let dir = TestDir::new("making");
    let engine = engine(&dir);
    let runs = Arc::default();
    let made = engine.make(shout("old", &runs)).await.unwrap();
    let done = Arc::new(AtomicUsize::new(0));
    let pruning = {
        let (engine, done) = (engine.clone(), Arc::clone(&done));
        std::thread::spawn(move || {
            while done.load(Ordering::SeqCst) == 0 {
                engine.prune(30 * DAY).unwrap();
            }
        })
    };
    for _ in 0..300 {
        age(&made.path);
        engine.make(shout("old", &runs)).await.unwrap();
        assert!(made.path.exists());
    }
    done.store(1, Ordering::SeqCst);
    pruning.join().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn prune_stays_in_its_directory() {
    let dir = TestDir::new("making");
    let engine = engine(&dir);
    let runs = Arc::default();

    let old = engine.make(shout("old", &runs)).await.unwrap();
    let used = engine.make(shout("used", &runs)).await.unwrap();
    let new = engine.make(shout("new", &runs)).await.unwrap();
    age(&old.path);
    age(&used.path);
    // Being asked for again counts as use.
    engine.make(shout("used", &runs)).await.unwrap();

    // None of these are the engine's.
    let cache = dir.path().join("cache");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(cache.join("notes")).unwrap();
    let own = used.path.parent().unwrap();
    std::fs::create_dir_all(own.join("nested")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let others = [
        cache.join("hashes.json"),
        cache.join("notes/keep.txt"),
        cache.join("artifacts/keep.txt"),
        own.join("nested/keep.txt"),
        outside.join("keep.txt"),
    ];
    for path in &others {
        std::fs::write(path, "").unwrap();
        age(path);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, cache.join("artifacts/linked")).unwrap();
        std::os::unix::fs::symlink(&others[4], own.join("link")).unwrap();
    }

    engine.prune(30 * DAY).unwrap();
    assert!(!old.path.exists());
    assert!(used.path.exists() && new.path.exists());
    for path in &others {
        assert!(path.exists(), "{path:?}");
    }
}

/// Each program has a directory, since its code can make something else of the same value.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_programs_that_ran_last_keep_what_they_made() {
    let dir = TestDir::new("making");
    let engine = engine(&dir);
    let made = engine.make(shout("mine", &Arc::default())).await.unwrap();
    let program = |days: u32| {
        let program = dir.path().join(format!("cache/artifacts/{days}"));
        std::fs::create_dir_all(program.join("shout")).unwrap();
        let marker = std::fs::File::create(program.join("last-run")).unwrap();
        marker.set_modified(SystemTime::now() - days * DAY).unwrap();
        program
    };
    let programs = [1, 2, 3, 4].map(program);
    engine.prune(30 * DAY).unwrap();
    let kept = programs.map(|program| program.exists());
    assert_eq!(kept, [true, true, false, false]);
    assert!(made.path.exists());
}
