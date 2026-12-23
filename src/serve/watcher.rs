//! Which files have changed, as soon as they are ready to be read.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context as _;
use notify::{
    Event, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher as _,
    event::{AccessKind, AccessMode, CreateKind, ModifyKind, RenameMode},
};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until},
};

use crate::{git, site::ROOTS};

/// What to look at again.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// Files and directories, from the site root.
    pub paths: BTreeSet<PathBuf>,
    /// Whether another commit may be checked out.
    pub head: bool,
}

/// The changes to a site's files, from when this was made.
pub struct Changes {
    events: mpsc::UnboundedReceiver<notify::Result<Event>>,
    waiting: Waiting,
    /// Dropping this ends the events.
    _watcher: RecommendedWatcher,
}

impl Changes {
    /// Watches the site in `root`, which has no symlinks in it.
    pub fn watch(root: &Path) -> anyhow::Result<Self> {
        let (sender, events) = mpsc::unbounded_channel();
        let config = notify::Config::default().with_event_kinds(EVENTS);
        // One that comes after the last was dropped is of no use to anyone.
        let send = move |event| _ = sender.send(event);
        let mut watcher = RecommendedWatcher::new(send, config)?;
        for directory in ["content", "static", "assets"] {
            let path = root.join(directory);
            if path.is_dir() {
                watcher
                    .watch(&path, RecursiveMode::Recursive)
                    .with_context(|| format!("failed to watch {path:?}"))?;
            }
        }
        // Git adds a line to it for each commit and each switch to another.
        let head_log = git::head_log(root);
        if let Some(directory) = head_log.as_deref().and_then(Path::parent) {
            watcher
                .watch(directory, RecursiveMode::NonRecursive)
                .with_context(|| format!("failed to watch {directory:?}"))?;
        }
        Ok(Self {
            events,
            waiting: Waiting {
                root: root.to_path_buf(),
                head_log,
                due: BTreeSet::new(),
            },
            _watcher: watcher,
        })
    }

    /// Waits for the next change. Nothing is lost if this is dropped before it is done.
    pub async fn next(&mut self) -> anyhow::Result<Change> {
        loop {
            let due = self.waiting.due.first().map(|(due, _)| *due);
            tokio::select! {
                event = self.events.recv() => {
                    self.waiting.add(event.context("the file watcher stopped")?);
                    // Whatever else came with it, so that all of it is one change.
                    while let Ok(event) = self.events.try_recv() {
                        self.waiting.add(event);
                    }
                }
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {}
            }
            let change = self.waiting.take(Instant::now());
            if change != Change::default() {
                return Ok(change);
            }
        }
    }
}

// --- Private implementation details ---

/// The events to ask for. Linux says when a file that was written is closed, and only then is
/// it whole. Elsewhere there is only each write.
const EVENTS: EventKindMask = {
    let everywhere = EventKindMask::CREATE
        .union(EventKindMask::REMOVE)
        .union(EventKindMask::MODIFY_NAME);
    match cfg!(target_os = "linux") {
        true => everywhere.union(EventKindMask::ACCESS_CLOSE),
        false => everywhere.union(EventKindMask::MODIFY_DATA),
    }
};

const NOW: &[Duration] = &[Duration::ZERO];
/// After the last write, where a file's end can't be seen.
const WRITTEN: &[Duration] = &[Duration::from_millis(10)];
/// Many editors move a file away before they write it again, and it should not be missed in
/// between.
const GONE: &[Duration] = &[Duration::from_millis(50)];
/// A new file is ready once it is closed, which says so itself. But a link never is.
const CREATED: &[Duration] = &[Duration::from_millis(50)];
/// A new directory can't be watched before it is there, and what is put into it meanwhile goes
/// unseen.
const NEW_DIRECTORY: &[Duration] = &[
    Duration::ZERO,
    Duration::from_millis(50),
    Duration::from_millis(500),
];
/// Git writes its log before it moves the branch.
const COMMITTED: &[Duration] = &[Duration::from_millis(50), Duration::from_secs(1)];

/// Something to look at again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// From the site root.
    Path(PathBuf),
    Head,
}

/// What has changed and can't be looked at yet.
struct Waiting {
    root: PathBuf,
    head_log: Option<PathBuf>,
    due: BTreeSet<(Instant, Place)>,
}

impl Waiting {
    fn add(&mut self, event: notify::Result<Event>) {
        let event = match event {
            Ok(event) if !event.need_rescan() => event,
            // Some events were lost, so anything can have changed.
            missed => {
                if let Err(error) = missed {
                    eprintln!("warning: failed to watch some files: {error}");
                }
                for root in ROOTS {
                    self.look_after(NOW, Place::Path(root.into()));
                }
                return self.look_after(COMMITTED, Place::Head);
            }
        };
        for path in event.paths {
            if self.head_log.as_ref() == Some(&path) {
                self.look_after(COMMITTED, Place::Head);
            } else if let Ok(relative) = path.strip_prefix(&self.root)
                && let Some(delays) = delays(&event.kind, &path)
            {
                self.look_after(delays, Place::Path(relative.to_path_buf()));
            }
        }
    }

    /// Looks at a place after each of these times, and not when it was going to before.
    fn look_after(&mut self, delays: &[Duration], place: Place) {
        self.due.retain(|(_, waiting)| *waiting != place);
        let now = Instant::now();
        let due = delays.iter().map(|delay| (now + *delay, place.clone()));
        self.due.extend(due);
    }

    /// What can be looked at by `now`.
    fn take(&mut self, now: Instant) -> Change {
        let mut change = Change::default();
        while self.due.first().is_some_and(|(due, _)| *due <= now)
            && let Some((_, place)) = self.due.pop_first()
        {
            match place {
                Place::Path(path) => _ = change.paths.insert(path),
                Place::Head => change.head = true,
            }
        }
        change
    }
}

/// How long after an event to look at the path it is about, or `None` if it says nothing new.
fn delays(kind: &EventKind, path: &Path) -> Option<&'static [Duration]> {
    match kind {
        EventKind::Create(CreateKind::Folder) => Some(NEW_DIRECTORY),
        EventKind::Create(_) => Some(CREATED),
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => Some(NOW),
        EventKind::Modify(ModifyKind::Name(name)) => match name {
            // Either name has had an event of its own.
            RenameMode::Both => None,
            RenameMode::To if path.is_dir() => Some(NEW_DIRECTORY),
            RenameMode::To => Some(NOW),
            _ => Some(GONE),
        },
        EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Any) => Some(WRITTEN),
        EventKind::Remove(_) => Some(GONE),
        _ => None,
    }
}
