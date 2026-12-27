use std::{
    any::Any,
    collections::HashMap,
    fmt::Debug,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use anyhow::Context as _;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tokio::sync::{Semaphore, watch};

use crate::{Disk, hex, sha256};

/// Slow, pure work that produces a file. The result depends only on the value and on the program, so
/// each file that it reads must be in the value too, as a [`Source`].
///
/// The value is identified by its JSON, so it must not hold a map without an order.
pub trait Make: Serialize + PartialEq + Debug + Send + Sync + 'static {
    /// Names the kind of work, and the directory its results are kept in.
    const KIND: &'static str;
    /// The extension of the files, without the dot.
    const EXTENSION: &'static str;

    /// Every file that [`Make::make`] reads.
    fn sources(&self) -> Vec<&Source>;

    /// Gives the file's contents. `disk` is for reading the [`Self::sources`].
    fn make(&self, disk: &dyn Disk) -> anyhow::Result<Vec<u8>>;
}

/// A file that slow work reads. A result is made again when the file changes, since this is part
/// of what identifies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// From the root of the disk.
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
    pub fn read(&self, disk: &dyn Disk) -> anyhow::Result<Vec<u8>> {
        let contents = disk
            .read(&self.path)
            .with_context(|| format!("failed to read {:?}", self.path))?;
        anyhow::ensure!(
            sha256(&contents) == self.hash,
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
    /// Computed on first use, and shared by the clones.
    hash: Arc<OnceLock<String>>,
}

impl Artifact {
    pub fn new(make: impl Make) -> Self {
        Self {
            make: Arc::new(make),
            hash: Arc::default(),
        }
    }

    /// The extension of its file, without the dot.
    pub fn extension(&self) -> &'static str {
        self.make.extension()
    }

    pub fn kind(&self) -> &'static str {
        self.make.kind()
    }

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

impl<M: Make> From<M> for Artifact {
    fn from(make: M) -> Self {
        Self::new(make)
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

/// Identifies what `make` produces in this program, without making it.
pub fn artifact_hash<M: Make>(make: &M) -> anyhow::Result<String> {
    let value = serde_json::to_vec(make)
        .with_context(|| format!("failed to serialise the {} to make", M::KIND))?;
    let mut hasher = Sha256::new();
    for part in [M::KIND.as_bytes(), &value] {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    Ok(hex(&hasher.finalize()[..16]))
}

pub(crate) struct Makes {
    disk: Arc<dyn Disk>,
    /// Has a directory for each program, named by [`program`]. Other code can make something else
    /// of the same value.
    artifacts: PathBuf,
    limit: Arc<Semaphore>,
    running: Arc<Mutex<Running>>,
}

impl Makes {
    pub fn new(disk: Arc<dyn Disk>, cache: PathBuf, limit: usize) -> Self {
        Self {
            disk,
            artifacts: cache.join("artifacts"),
            limit: Arc::new(Semaphore::new(limit)),
            running: Arc::default(),
        }
    }

    pub async fn make(&self, artifact: Artifact) -> anyhow::Result<Made> {
        let hash = artifact.hash()?;
        let file = format!("{hash}.{}", artifact.make.extension());
        let path = self.own().join(artifact.kind()).join(file);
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
        self.prune_programs()?;
        for kind in entries(&self.own())? {
            if !kind.file_type()?.is_dir() {
                continue;
            }
            for file in entries(&kind.path())? {
                // Locked until the file is gone, so that a request can't find it in between. A
                // run marks its file as used before it leaves the list.
                let running = self.running.lock();
                if !running.contains_key(&file.path()) {
                    remove_if_older(&file, oldest)?;
                }
            }
        }
        Ok(())
    }

    /// The directory of this program.
    fn own(&self) -> PathBuf {
        self.artifacts.join(program())
    }

    /// Deletes what other programs have made, but for the few that ran last: such as the server and
    /// the builder, which are compiled differently. One that is running makes its files again.
    fn prune_programs(&self) -> anyhow::Result<()> {
        mark_as_running(&self.own())?;
        let mut programs = Vec::new();
        for program in entries(&self.artifacts)? {
            let marker = std::fs::metadata(program.path().join(LAST_RUN));
            // Anything without one isn't the engine's.
            if let Ok(last_run) = marker.and_then(|marker| marker.modified())
                && program.file_type()?.is_dir()
            {
                programs.push((last_run, program.path()));
            }
        }
        programs.sort_unstable_by(|a, b| b.cmp(a));
        for (_, old) in programs.into_iter().skip(PROGRAMS) {
            match std::fs::remove_dir_all(&old) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error).with_context(|| format!("failed to delete {old:?}"));
                }
                _ => {}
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
        tokio::spawn(task.run(artifact, Arc::clone(&self.disk), Arc::clone(&self.limit)));
        receiver
    }
}

// --- Private implementation details ---

/// How many programs keep what they have made.
const PROGRAMS: usize = 3;
/// A file in the directory of a program, last written when the program last ran.
const LAST_RUN: &str = "last-run";

fn mark_as_running(own: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(own)
        .and_then(|()| std::fs::write(own.join(LAST_RUN), ""))
        .with_context(|| format!("failed to write to {own:?}"))
}

/// Identifies the running program: any change to its code gives another. So nothing has to say
/// which code a result depends on.
fn program() -> &'static str {
    static PROGRAM: LazyLock<String> = LazyLock::new(|| {
        let contents = std::env::current_exe().and_then(std::fs::read);
        match contents {
            Ok(contents) => sha256(&contents)[..16].to_string(),
            // Then it shares nothing with any other run.
            Err(_) => format!("unknown-{}", std::process::id()),
        }
    });
    &PROGRAM
}

trait AnyMake: Any + Debug + Send + Sync {
    fn kind(&self) -> &'static str;
    fn extension(&self) -> &'static str;
    fn sources(&self) -> Vec<&Source>;
    fn hash(&self) -> anyhow::Result<String>;
    fn make(&self, disk: &dyn Disk) -> anyhow::Result<Vec<u8>>;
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

    fn make(&self, disk: &dyn Disk) -> anyhow::Result<Vec<u8>> {
        Make::make(self, disk)
    }

    fn is_equal(&self, other: &dyn AnyMake) -> bool {
        (other as &dyn Any).downcast_ref() == Some(self)
    }
}

/// What is being made, by the file it goes to.
type Running = HashMap<PathBuf, watch::Receiver<Finished>>;

/// How a run ended, or `None` while it goes on. The error is text, since everyone waiting gets it.
type Finished = Option<Result<(), Arc<str>>>;

/// However the work ends, dropping this takes it off the list and wakes everyone waiting. A
/// failure isn't remembered, so the next request tries again.
struct Task {
    running: Arc<Mutex<Running>>,
    path: PathBuf,
    sender: watch::Sender<Finished>,
    result: Result<(), Arc<str>>,
}

impl Task {
    async fn run(mut self, artifact: Artifact, disk: Arc<dyn Disk>, limit: Arc<Semaphore>) {
        self.result = make_file(artifact, self.path.clone(), disk, limit)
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
    disk: Arc<dyn Disk>,
    limit: Arc<Semaphore>,
) -> anyhow::Result<()> {
    let existing = path.clone();
    if tokio::task::spawn_blocking(move || refresh(&existing)).await? {
        return Ok(());
    }
    let permit = limit.acquire_owned().await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        // `path` is in a directory for its kind, in that of the program.
        if let Some(own) = path.ancestors().nth(2)
            && !own.join(LAST_RUN).exists()
        {
            mark_as_running(own)?;
        }
        write_whole(&path, &artifact.make.make(&*disk)?)
    })
    .await?
}

/// Whether the file is there. If so it now counts as used, for [`Makes::prune`].
fn refresh(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    // If this fails, the file may be pruned too early, and is then made again.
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
pub(crate) fn write_whole(path: &Path, contents: &[u8]) -> anyhow::Result<()> {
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
