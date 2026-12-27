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
use paxsite_content::{HEAD, head_log};
use paxsite_engine::is_temporary;
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until},
};

use crate::{
    site::layout::{ROOTS, source_directories},
    util::warn,
};

/// The changes to a site's files, from when this was made.
pub struct Changes {
    /// With no symlinks in it.
    root: PathBuf,
    events: mpsc::UnboundedReceiver<notify::Result<Event>>,
    waiting: Waiting,
    /// Dropping this ends the events.
    watcher: RecommendedWatcher,
    head_log: Option<PathBuf>,
}

impl Changes {
    /// `root` must have no symlinks in it.
    pub fn watch(root: &Path) -> anyhow::Result<Self> {
        let (sender, events) = mpsc::unbounded_channel();
        let config = notify::Config::default()
            .with_event_kinds(EVENTS)
            .with_follow_symlinks(false);
        // This fails once nobody waits for events any more.
        let send = move |event| _ = sender.send(event);
        let mut changes = Self {
            root: root.to_path_buf(),
            events,
            waiting: Waiting::default(),
            watcher: RecommendedWatcher::new(send, config)?,
            // Git adds a line to it for each commit and each switch to another.
            head_log: head_log(root),
        };
        // The root is watched for the source directories themselves, which can go and come back.
        let head_logs = changes.head_log.as_deref().and_then(Path::parent);
        for directory in [Some(root), head_logs].into_iter().flatten() {
            (changes.watcher)
                .watch(directory, RecursiveMode::NonRecursive)
                .with_context(|| format!("failed to watch {directory:?}"))?;
        }
        for directory in source_directories() {
            changes.watch_tree(&root.join(directory))?;
        }
        Ok(changes)
    }

    /// Waits for the next change, and gives the files and directories to look at again, from the
    /// site root. No event is lost if this is dropped early.
    pub async fn next(&mut self) -> anyhow::Result<BTreeSet<PathBuf>> {
        loop {
            let due = self.waiting.due.first().map(|due| due.at);
            tokio::select! {
                event = self.events.recv() => {
                    self.add(event.context("the file watcher stopped")?);
                    // Events that come together are one change.
                    while let Ok(event) = self.events.try_recv() {
                        self.add(event);
                    }
                }
                () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {}
            }
            let paths = self.waiting.take(Instant::now());
            if !paths.is_empty() {
                return Ok(paths);
            }
        }
    }
}

// --- Private implementation details ---

impl Changes {
    fn add(&mut self, event: notify::Result<Event>) {
        let event = match event {
            Ok(event) if !event.need_rescan() => event,
            // Some events were lost, so anything can have changed, and there can be new directories
            // that aren't watched.
            Ok(_) => {
                for directory in source_directories() {
                    if let Err(error) = self.watch_tree(&self.root.join(directory)) {
                        warn(format!("{error:#}"));
                    }
                }
                return self.look_at_everything();
            }
            // It isn't watched again, since that could fail in the same way for ever.
            Err(error) => {
                warn(format!("failed to watch some files: {error}"));
                if error.paths.is_empty() {
                    return self.look_at_everything();
                }
                Event {
                    paths: error.paths,
                    ..Event::new(EventKind::Modify(ModifyKind::Any))
                }
            }
        };
        for path in event.paths {
            if self.head_log.as_ref() == Some(&path) {
                self.waiting.look_after(COMMITTED, HEAD.into());
            } else if let Some(happened) = Happened::of(&event.kind, &path)
                && let Ok(inside) = path.strip_prefix(&self.root)
                && concerns_sources(inside)
            {
                // One that has gone and come back has to be watched again.
                let is_whole = |directory| inside == Path::new(directory);
                if source_directories().into_iter().any(is_whole)
                    && let Err(error) = self.watch_tree(&path)
                {
                    warn(format!("{error:#}"));
                }
                self.waiting.look_after(happened.delays(), inside.into());
            }
        }
    }

    fn look_at_everything(&mut self) {
        for root in ROOTS {
            self.waiting.look_after(NOW, root.into());
        }
        self.waiting.look_after(COMMITTED, HEAD.into());
    }

    /// Watches everything in a directory, if it is there.
    fn watch_tree(&mut self, directory: &Path) -> anyhow::Result<()> {
        // An earlier directory of this name can still be watched.
        let _ = self.watcher.unwatch(directory);
        if directory.is_dir() {
            (self.watcher)
                .watch(directory, RecursiveMode::Recursive)
                .with_context(|| format!("failed to watch {directory:?}"))?;
        }
        Ok(())
    }
}

/// Whether a path is that of a source, or above some.
fn concerns_sources(path: &Path) -> bool {
    let is_root = |root: &&str| path.starts_with(root) || Path::new(root).starts_with(path);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    ROOTS.iter().any(is_root) && !is_temporary(&name)
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Happened {
    /// A file was written and closed, so it is whole.
    Written,
    /// A part of a file was written, on a system that doesn't say when it is closed.
    Writing,
    /// A file was made.
    Created,
    /// A file was moved there, so it is whole.
    Arrived,
    /// A directory was made or moved there.
    NewDirectory,
    Gone,
}

impl Happened {
    /// `None` if the event changes nothing at the path.
    fn of(event: &EventKind, path: &Path) -> Option<Self> {
        match event {
            EventKind::Create(CreateKind::Folder) => Some(Self::NewDirectory),
            EventKind::Create(_) => Some(Self::Created),
            EventKind::Access(AccessKind::Close(AccessMode::Write)) => Some(Self::Written),
            EventKind::Modify(ModifyKind::Name(name)) => match name {
                // Each of the two names has an event of its own.
                RenameMode::Both => None,
                RenameMode::To if path.is_dir() => Some(Self::NewDirectory),
                RenameMode::To => Some(Self::Arrived),
                _ => Some(Self::Gone),
            },
            EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Any) => Some(Self::Writing),
            EventKind::Remove(_) => Some(Self::Gone),
            _ => None,
        }
    }

    /// When to look at the path, in milliseconds after the event.
    fn delays(self) -> &'static [u64] {
        match self {
            Self::Written | Self::Arrived => NOW,
            // After the last write.
            Self::Writing => &[10],
            // It has another event once it is closed, unless it is a hard link.
            Self::Created => &[50],
            // What is put into it before it is watched goes unseen.
            Self::NewDirectory => &[0, 50, 500],
            // Many editors move a file away before they write it again. It shouldn't be reported as
            // gone in between.
            Self::Gone => &[50],
        }
    }
}

const NOW: &[u64] = &[0];
/// Git writes its log before it moves the branch.
const COMMITTED: &[u64] = &[50, 1000];

/// What has changed and can't be looked at yet.
#[derive(Default)]
struct Waiting {
    /// The earliest first.
    due: BTreeSet<Due>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Due {
    at: Instant,
    /// From the site root.
    path: PathBuf,
}

impl Waiting {
    /// Looks at a path after each of these times, in milliseconds. They replace those that were
    /// planned for it.
    fn look_after(&mut self, delays: &[u64], path: PathBuf) {
        self.due.retain(|due| due.path != path);
        let now = Instant::now();
        let due = delays.iter().map(|delay| Due {
            at: now + Duration::from_millis(*delay),
            path: path.clone(),
        });
        self.due.extend(due);
    }

    /// What is due by `now`.
    fn take(&mut self, now: Instant) -> BTreeSet<PathBuf> {
        let mut paths = BTreeSet::new();
        while self.due.first().is_some_and(|due| due.at <= now) {
            paths.extend(self.due.pop_first().map(|due| due.path));
        }
        paths
    }
}

#[cfg(test)]
mod tests {
    use notify::event::Flag;
    use paxsite_testing::TestDir;

    use super::*;

    /// A site with a note, and its watcher.
    fn site() -> (TestDir, PathBuf, Changes) {
        let directory = TestDir::new("watcher");
        let root = directory.path().canonicalize().unwrap().join("site");
        for made in ROOTS.iter().map(|name| root.join(name)) {
            std::fs::create_dir_all(made).unwrap();
        }
        std::fs::create_dir(root.join("content/notes")).unwrap();
        std::fs::write(root.join("content/notes/A.md"), "text").unwrap();
        let changes = Changes::watch(&root).unwrap();
        (directory, root, changes)
    }

    /// Every path that is reported, until there has been none for longer than the longest delay.
    async fn reported(changes: &mut Changes) -> BTreeSet<PathBuf> {
        let mut paths = BTreeSet::new();
        let wait = Duration::from_millis(700);
        while let Ok(change) = tokio::time::timeout(wait, changes.next()).await {
            paths.extend(change.unwrap());
        }
        paths
    }

    fn paths<const N: usize>(paths: [&str; N]) -> BTreeSet<PathBuf> {
        paths.map(PathBuf::from).into()
    }

    #[tokio::test]
    async fn only_sources_are_reported() {
        let (_directory, root, mut changes) = site();
        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        std::fs::create_dir(root.join("target")).unwrap();
        std::fs::write(root.join("content/notes/A.md~"), "").unwrap();
        // Nor is reading one.
        std::fs::read(root.join("content/notes/A.md")).unwrap();
        std::fs::read_dir(root.join("content/notes"))
            .unwrap()
            .count();
        assert_eq!(reported(&mut changes).await, paths([]));
        std::fs::write(root.join("content/notes/A.md"), "more").unwrap();
        assert_eq!(reported(&mut changes).await, paths(["content/notes/A.md"]));
    }

    #[tokio::test]
    async fn every_root_is_watched() {
        let (_directory, root, mut changes) = site();
        let files: BTreeSet<_> = ROOTS
            .iter()
            .map(|name| Path::new(name).join("new"))
            .collect();
        for file in &files {
            std::fs::write(root.join(file), "").unwrap();
        }
        assert_eq!(reported(&mut changes).await, files);
    }

    #[tokio::test]
    async fn a_directory_that_comes_back_is_watched_again() {
        let (_directory, root, mut changes) = site();
        for name in ["content", "static"] {
            let (path, away) = (root.join(name), root.join("away"));
            std::fs::rename(&path, &away).unwrap();
            assert!(reported(&mut changes).await.contains(Path::new(name)));
            // A new directory of the same name, as copying it back makes.
            std::fs::create_dir_all(path.join("notes")).unwrap();
            assert!(reported(&mut changes).await.contains(Path::new(name)));
            std::fs::write(path.join("notes/B.md"), "").unwrap();
            let file = format!("{name}/notes/B.md");
            assert_eq!(reported(&mut changes).await, paths([&file]));
            std::fs::remove_dir_all(&away).unwrap();
            reported(&mut changes).await;
        }
    }

    #[tokio::test]
    async fn everything_is_looked_at_once_events_are_lost() {
        let (_directory, root, mut changes) = site();
        // As if the events for this had been lost.
        changes.watcher.unwatch(&root.join("content")).unwrap();
        std::fs::create_dir(root.join("content/new")).unwrap();
        let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        changes.add(Ok(lost));
        let roots: BTreeSet<_> = ROOTS.iter().map(PathBuf::from).collect();
        assert_eq!(changes.next().await.unwrap(), roots);
        assert_eq!(reported(&mut changes).await, paths([HEAD]));
        std::fs::write(root.join("content/new/file"), "").unwrap();
        let reported = reported(&mut changes).await;
        assert!(
            reported.contains(Path::new("content/new/file")),
            "{reported:?}"
        );
    }

    #[tokio::test]
    async fn events_that_come_together_are_one_change() {
        let (_directory, root, mut changes) = site();
        for n in 0..50 {
            std::fs::write(root.join(format!("static/{n}")), "").unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(changes.next().await.unwrap().len(), 50);
    }

    #[test]
    fn paths_are_looked_at_as_often_as_they_need() {
        let mut waiting = Waiting::default();
        let new = PathBuf::from("content/new");
        let start = Instant::now();
        waiting.look_after(Happened::NewDirectory.delays(), new.clone());
        waiting.look_after(COMMITTED, HEAD.into());
        // A little later than each is due, since the clock goes on meanwhile.
        for (after, expected) in [
            (20, &["content/new"][..]),
            (80, &[HEAD, "content/new"]),
            (450, &[]),
            (600, &["content/new"]),
            (1100, &[HEAD]),
            (9999, &[]),
        ] {
            let looked = waiting.take(start + Duration::from_millis(after));
            let expected = expected.iter().map(PathBuf::from);
            assert_eq!(looked, expected.collect::<BTreeSet<_>>(), "{after}");
        }

        // The last event counts.
        waiting.look_after(Happened::Gone.delays(), new.clone());
        waiting.look_after(Happened::Written.delays(), new);
        assert_eq!(waiting.due.len(), 1);
    }
}
