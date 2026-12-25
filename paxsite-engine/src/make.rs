//! Slow work whose results are kept on disk.

use std::{
    any::Any,
    collections::HashMap,
    fmt::Debug,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use anyhow::Context as _;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tokio::sync::{Semaphore, watch};

/// Slow, pure work that produces a file. The result depends only on the value and
/// [`Make::version`], so each file that it reads must be in the value too, as a [`Source`].
///
/// The value is identified by its JSON, so it must not hold a map without an order.
pub trait Make: Serialize + PartialEq + Debug + Send + Sync + 'static {
    /// Names the kind of work, and the directory its results are kept in.
    const KIND: &'static str;
    /// The extension of the files, which their names end in.
    const EXTENSION: &'static str;

    /// Changes whenever the same value would give a different result, such as with the code
    /// that makes it.
    fn version() -> String;

    /// Every file that [`Make::make`] reads.
    fn sources(&self) -> Vec<&Source>;

    /// Gives the file's contents. `root` is where relative paths in the value start. It is
    /// not part of what identifies the result.
    fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>>;
}

/// A file that slow work reads. A result is made again when the file changes, since this is part
/// of what identifies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// From the engine's root.
    pub path: PathBuf,
    /// Its SHA-256 when the work was asked for, or empty if it wasn't there.
    pub hash: String,
}

impl Source {
    pub fn is_missing(&self) -> bool {
        self.hash.is_empty()
    }

    /// Reads the file. Fails if it has changed since the work was asked for, or the result
    /// would be kept as if it were made from the earlier contents.
    pub fn read(&self, root: &Path) -> anyhow::Result<Vec<u8>> {
        let contents = std::fs::read(root.join(&self.path))
            .with_context(|| format!("failed to read {:?}", self.path))?;
        anyhow::ensure!(
            hex(&Sha256::digest(&contents)) == self.hash,
            "{:?} changed while it was in use",
            self.path
        );
        Ok(contents)
    }
}

/// A file that can be made, by a [`Make`] of any kind. Two are equal if their values are.
#[derive(Debug, Clone)]
pub struct Artifact {
    make: Arc<dyn AnyMake>,
    /// Worked out once, when it is first asked for, since the clones can be asked for it often.
    hash: Arc<OnceLock<String>>,
}

impl Artifact {
    pub fn new(make: impl Make) -> Self {
        Self {
            make: Arc::new(make),
            hash: Arc::default(),
        }
    }

    /// See [`Make::KIND`].
    pub fn kind(&self) -> &'static str {
        self.make.kind()
    }

    /// See [`Make::sources`].
    pub fn sources(&self) -> Vec<&Source> {
        self.make.sources()
    }

    /// See [`artifact_hash`].
    pub fn hash(&self) -> anyhow::Result<String> {
        if let Some(hash) = self.hash.get() {
            return Ok(hash.clone());
        }
        let hash = self.make.hash()?;
        Ok(self.hash.get_or_init(|| hash).clone())
    }
}

impl PartialEq for Artifact {
    fn eq(&self, other: &Self) -> bool {
        self.make.is_equal(&*other.make)
    }
}

/// The file of an [`Artifact`]. It must not be changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub path: PathBuf,
    /// See [`artifact_hash`].
    pub hash: String,
}

/// Identifies what `make` produces, without making it.
pub fn artifact_hash<M: Make>(make: &M) -> anyhow::Result<String> {
    let value = serde_json::to_vec(make)
        .with_context(|| format!("failed to serialise the {} to make", M::KIND))?;
    let mut hasher = Sha256::new();
    for part in [M::KIND.as_bytes(), M::version().as_bytes(), &value] {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    Ok(hex(&hasher.finalize()[..16]))
}

pub(crate) struct Makes {
    root: PathBuf,
    artifacts: PathBuf,
    limit: Arc<Semaphore>,
    running: Arc<Mutex<Running>>,
}

impl Makes {
    pub fn new(root: PathBuf, cache: PathBuf, limit: usize) -> Self {
        Self {
            root,
            artifacts: cache.join("artifacts"),
            limit: Arc::new(Semaphore::new(limit)),
            running: Arc::default(),
        }
    }

    pub async fn make(&self, artifact: Artifact) -> anyhow::Result<Made> {
        let hash = artifact.hash()?;
        let file = format!("{hash}.{}", artifact.make.extension());
        let path = self.artifacts.join(artifact.kind()).join(file);
        let mut result = self.begin(artifact, &path);
        let result = match result.wait_for(Option::is_some).await {
            Ok(result) => result.clone().expect("it was waited for"),
            Err(_) => Err("the work was stopped".into()),
        };
        match result {
            Ok(()) => Ok(Made { path, hash }),
            Err(message) => Err(anyhow::anyhow!("{message}")),
        }
    }

    pub fn prune(&self, max_age: Duration) -> anyhow::Result<()> {
        let Some(oldest) = SystemTime::now().checked_sub(max_age) else {
            return Ok(());
        };
        for kind in entries(&self.artifacts)? {
            if !kind.file_type()?.is_dir() {
                continue;
            }
            for file in entries(&kind.path())? {
                // Held until the file is gone, so that a request can't find it in between. One
                // that is under way marks the file as used before it leaves the list.
                let running = self.running.lock();
                if !running.contains_key(&file.path()) {
                    remove_if_older(&file, oldest)?;
                }
            }
        }
        Ok(())
    }

    /// Joins the run that is making `path`, or starts one.
    fn begin(&self, artifact: Artifact, path: &Path) -> watch::Receiver<Finished> {
        let (task, receiver) = {
            let mut running = self.running.lock();
            if let Some(receiver) = running.get(path) {
                return receiver.clone();
            }
            let (sender, receiver) = watch::channel(None);
            running.insert(path.to_path_buf(), receiver.clone());
            let task = Task {
                running: Arc::clone(&self.running),
                path: path.to_path_buf(),
                sender,
                result: Err("the work was stopped".into()),
            };
            (task, receiver)
        };
        tokio::spawn(task.run(artifact, self.root.clone(), Arc::clone(&self.limit)));
        receiver
    }
}

// --- Private implementation details ---

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A [`Make`] whose type doesn't matter.
trait AnyMake: Any + Debug + Send + Sync {
    fn kind(&self) -> &'static str;
    fn extension(&self) -> &'static str;
    fn sources(&self) -> Vec<&Source>;
    fn hash(&self) -> anyhow::Result<String>;
    fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>>;
    fn is_equal(&self, other: &dyn AnyMake) -> bool;
}

impl<M: Make> AnyMake for M {
    fn kind(&self) -> &'static str {
        M::KIND
    }

    fn extension(&self) -> &'static str {
        M::EXTENSION
    }

    fn sources(&self) -> Vec<&Source> {
        Make::sources(self)
    }

    fn hash(&self) -> anyhow::Result<String> {
        artifact_hash(self)
    }

    fn make(&self, root: &Path) -> anyhow::Result<Vec<u8>> {
        Make::make(self, root)
    }

    fn is_equal(&self, other: &dyn AnyMake) -> bool {
        (other as &dyn Any).downcast_ref() == Some(self)
    }
}

/// What is being made, by the file it goes to.
type Running = HashMap<PathBuf, watch::Receiver<Finished>>;

/// The end of a run. The error is shared, so it is kept as text.
type Finished = Option<Result<(), Arc<str>>>;

/// However it ends, dropping this takes the work off the list and wakes everyone waiting.
/// A failure is not remembered.
struct Task {
    running: Arc<Mutex<Running>>,
    path: PathBuf,
    sender: watch::Sender<Finished>,
    result: Result<(), Arc<str>>,
}

impl Task {
    async fn run(mut self, artifact: Artifact, root: PathBuf, limit: Arc<Semaphore>) {
        self.result = make_file(artifact, self.path.clone(), root, limit)
            .await
            .map_err(|error| format!("{error:#}").into());
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.running.lock().remove(&self.path);
        let result = std::mem::replace(&mut self.result, Ok(()));
        self.sender.send_replace(Some(result));
    }
}

async fn make_file(
    artifact: Artifact,
    path: PathBuf,
    root: PathBuf,
    limit: Arc<Semaphore>,
) -> anyhow::Result<()> {
    let existing = path.clone();
    if tokio::task::spawn_blocking(move || refresh(&existing)).await? {
        return Ok(());
    }
    let permit = limit.acquire_owned().await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        write_whole(&path, &artifact.make.make(&root)?)
    })
    .await?
}

/// Whether the file is there. If so it now counts as used, for [`Makes::prune`].
fn refresh(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    // Failing only means that it may be made again some day.
    let _ = file.set_modified(SystemTime::now());
    true
}

/// Removes a file last used before `oldest`. Another process can be making and pruning files
/// here too, so one that is already gone is no error.
fn remove_if_older(file: &std::fs::DirEntry, oldest: SystemTime) -> anyhow::Result<()> {
    let removed = file.metadata().and_then(|metadata| {
        if metadata.is_file() && metadata.modified()? < oldest {
            std::fs::remove_file(file.path())?;
        }
        Ok(())
    });
    match removed {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        removed => removed.with_context(|| format!("failed to prune {:?}", file.path())),
    }
}

/// Writes a file so that nobody sees part of it, even after a power failure: whatever is
/// under the final name is trusted from then on.
fn write_whole(path: &Path, contents: &[u8]) -> anyhow::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let directory = path.parent().context("the file has no directory")?;
    std::fs::create_dir_all(directory)
        .with_context(|| format!("failed to create {directory:?}"))?;
    let temporary = path.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let written = std::fs::File::create(&temporary)
        .and_then(|mut file| {
            file.write_all(contents)?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temporary, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written.with_context(|| format!("failed to write {path:?}"))
}

/// A directory's entries, or none if it doesn't exist.
fn entries(directory: &Path) -> anyhow::Result<Vec<std::fs::DirEntry>> {
    match std::fs::read_dir(directory) {
        Ok(entries) => Ok(entries.collect::<Result<_, _>>()?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).with_context(|| format!("failed to read {directory:?}")),
    }
}
