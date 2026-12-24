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

use crate::{
    diagnostics::warn,
    git,
    layout::{ROOTS, source_directories},
    site::concerns_sources,
};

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
    /// The site's, with no symlinks in it.
    root: PathBuf,
    events: mpsc::UnboundedReceiver<notify::Result<Event>>,
    waiting: Waiting,
    /// Dropping this ends the events.
    watcher: RecommendedWatcher,
    links: Vec<Link>,
    head_log: Option<PathBuf>,
}

impl Changes {
    /// Watches the site in `root`, which has no symlinks in it.
    pub fn watch(root: &Path) -> anyhow::Result<Self> {
        let (sender, events) = mpsc::unbounded_channel();
        let config = notify::Config::default()
            .with_event_kinds(EVENTS)
            .with_follow_symlinks(false);
        // One that comes after the last was dropped is of no use to anyone.
        let send = move |event| _ = sender.send(event);
        let mut changes = Self {
            root: root.to_path_buf(),
            events,
            waiting: Waiting::default(),
            watcher: RecommendedWatcher::new(send, config)?,
            links: vec![],
            // Git adds a line to it for each commit and each switch to another.
            head_log: git::head_log(root),
        };
        // For the directories themselves, which can go and come back.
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

    /// Waits for the next change. Nothing is lost if this is dropped before it is done.
    pub async fn next(&mut self) -> anyhow::Result<Change> {
        loop {
            let due = self.waiting.due.first().map(|(due, _)| *due);
            tokio::select! {
                event = self.events.recv() => {
                    self.add(event.context("the file watcher stopped")?);
                    // Whatever else came with it, so that all of it is one change.
                    while let Ok(event) = self.events.try_recv() {
                        self.add(event);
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

/// A link. What it leads to, and everything in there if that is a directory, has another name
/// through it, and an event only ever has one.
struct Link {
    path: PathBuf,
    /// Where it leads, with no symlinks on the way.
    target: PathBuf,
}

impl Changes {
    fn add(&mut self, event: notify::Result<Event>) {
        let event = match event {
            Ok(event) if !event.need_rescan() => event,
            // Some events were lost, so anything can have changed, and new directories be there
            // that nobody watches.
            Ok(_) => {
                for directory in source_directories() {
                    if let Err(error) = self.watch_tree(&self.root.join(directory)) {
                        warn(format!("{error:#}"));
                    }
                }
                return self.look_at_everything();
            }
            // Watching it again could fail in the same way, without end.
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
                self.waiting.look_after(COMMITTED, Place::Head);
            } else if let Some(happened) = Happened::of(&event.kind, &path) {
                if happened.is_to_another() {
                    self.follow(&path);
                }
                for name in self.names(&path) {
                    let place = Place::Path(name);
                    self.waiting.look_after(happened.delays(), place);
                }
            }
        }
    }

    fn look_at_everything(&mut self) {
        for root in ROOTS {
            self.waiting.look_after(NOW, Place::Path(root.into()));
        }
        self.waiting.look_after(COMMITTED, Place::Head);
    }

    /// Watches everything in a directory, if it is there, and in those that links in it lead to.
    fn watch_tree(&mut self, directory: &Path) -> anyhow::Result<()> {
        // There can have been another by this name.
        let _ = self.watcher.unwatch(directory);
        self.links.retain(|link| !link.path.starts_with(directory));
        if directory.is_dir() {
            (self.watcher)
                .watch(directory, RecursiveMode::Recursive)
                .with_context(|| format!("failed to watch {directory:?}"))?;
            self.find_links(directory);
        }
        Ok(())
    }

    /// Keeps up with what came to be at a path, or is gone from there.
    fn follow(&mut self, path: &Path) {
        let is_whole = |name| *path == self.root.join(name);
        if source_directories().into_iter().any(is_whole) {
            if let Err(error) = self.watch_tree(path) {
                warn(format!("{error:#}"));
            }
            return;
        }
        self.links.retain(|link| !link.path.starts_with(path));
        match path.symlink_metadata() {
            Ok(metadata) if metadata.is_symlink() => self.add_link(path),
            Ok(metadata) if metadata.is_dir() => self.find_links(path),
            _ => {}
        }
    }

    fn find_links(&mut self, directory: &Path) {
        let entries = std::fs::read_dir(directory).into_iter().flatten();
        for entry in entries.flatten() {
            let path = entry.path();
            let concerns = path.strip_prefix(&self.root).is_ok_and(concerns_sources);
            match entry.file_type() {
                Ok(kind) if kind.is_symlink() => self.add_link(&path),
                Ok(kind) if kind.is_dir() && concerns => self.find_links(&path),
                _ => {}
            }
        }
    }

    fn add_link(&mut self, path: &Path) {
        let Ok(target) = path.canonicalize() else {
            return;
        };
        // What is in the site is watched by its own name.
        let is_inside = source_directories()
            .into_iter()
            .any(|name| target.starts_with(self.root.join(name)));
        if !is_inside && let Err(error) = self.watcher.watch(path, RecursiveMode::Recursive) {
            warn(format!("failed to watch {path:?}: {error}"));
        }
        self.links.push(Link {
            path: path.to_path_buf(),
            target,
        });
    }

    /// Every name in the site of what an event calls `path`, from the site's root.
    fn names(&self, path: &Path) -> BTreeSet<PathBuf> {
        let mut names = BTreeSet::from([path.to_path_buf()]);
        for link in &self.links {
            if let Ok(rest) = path.strip_prefix(&link.path)
                && rest != Path::new("")
            {
                names.insert(link.target.join(rest));
            }
        }
        for link in &self.links {
            let through = |name: &PathBuf| match name.strip_prefix(&link.target).ok()? {
                rest if rest == Path::new("") => Some(link.path.clone()),
                rest => Some(link.path.join(rest)),
            };
            let others: Vec<_> = names.iter().filter_map(through).collect();
            names.extend(others);
        }
        let names = names
            .iter()
            .filter_map(|name| name.strip_prefix(&self.root).ok());
        names
            .filter(|name| concerns_sources(name))
            .map(Path::to_path_buf)
            .collect()
    }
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

/// What has happened at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Happened {
    /// A file was written and closed, so it is whole.
    Written,
    /// A part of a file was written, where its end can't be seen.
    Writing,
    /// A file or a link was made.
    Created,
    /// A file or a link was moved there, as whole as it was before.
    Arrived,
    /// A directory was made or moved there.
    NewDirectory,
    /// What was there is gone.
    Gone,
}

impl Happened {
    /// What an event says of a path, or `None` if that is nothing new.
    fn of(event: &EventKind, path: &Path) -> Option<Self> {
        match event {
            EventKind::Create(CreateKind::Folder) => Some(Self::NewDirectory),
            EventKind::Create(_) => Some(Self::Created),
            EventKind::Access(AccessKind::Close(AccessMode::Write)) => Some(Self::Written),
            EventKind::Modify(ModifyKind::Name(name)) => match name {
                // Either name has had an event of its own.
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

    /// Whether something else is at the path than before, or nothing, and not the same file with
    /// other contents.
    fn is_to_another(self) -> bool {
        match self {
            Self::Written | Self::Writing => false,
            Self::Created | Self::Arrived | Self::NewDirectory | Self::Gone => true,
        }
    }

    /// When to look at the path, in milliseconds from then.
    fn delays(self) -> &'static [u64] {
        match self {
            Self::Written | Self::Arrived => NOW,
            // After the last write.
            Self::Writing => &[10],
            // A new file is ready once it is closed, which says so itself. But a link never is.
            Self::Created => &[50],
            // It can't be watched before it is there, and what is put into it meanwhile goes
            // unseen.
            Self::NewDirectory => &[0, 50, 500],
            // Many editors move a file away before they write it again, and it should not be
            // missed in between.
            Self::Gone => &[50],
        }
    }
}

const NOW: &[u64] = &[0];
/// Git writes its log before it moves the branch.
const COMMITTED: &[u64] = &[50, 1000];

/// Something to look at again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// From the site root.
    Path(PathBuf),
    Head,
}

/// What has changed and can't be looked at yet.
#[derive(Default)]
struct Waiting {
    due: BTreeSet<(Instant, Place)>,
}

impl Waiting {
    /// Looks at a place after each of these times, in milliseconds, and not when it was going to
    /// before.
    fn look_after(&mut self, delays: &[u64], place: Place) {
        self.due.retain(|(_, waiting)| *waiting != place);
        let now = Instant::now();
        let due = delays.iter().map(|delay| {
            let due = now + Duration::from_millis(*delay);
            (due, place.clone())
        });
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

#[cfg(test)]
mod tests {
    use notify::event::Flag;
    use paxsite_testing::TestDir;

    use super::*;

    /// A site with a note, and what is reported of it.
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

    /// All that is reported until nothing has been for longer than anything waits.
    async fn reported(changes: &mut Changes) -> BTreeSet<PathBuf> {
        let mut paths = BTreeSet::new();
        let wait = Duration::from_millis(700);
        while let Ok(change) = tokio::time::timeout(wait, changes.next()).await {
            paths.extend(change.unwrap().paths);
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
            // Another one, as copying it back would make.
            std::fs::create_dir_all(path.join("notes")).unwrap();
            assert!(reported(&mut changes).await.contains(Path::new(name)));
            std::fs::write(path.join("notes/B.md"), "").unwrap();
            let file = format!("{name}/notes/B.md");
            assert_eq!(reported(&mut changes).await, paths([&file]));
            std::fs::remove_dir_all(&away).unwrap();
            reported(&mut changes).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_file_is_reported_by_all_of_its_names() {
        use std::os::unix::fs::symlink;

        let (directory, root, mut changes) = site();
        let outside = directory.path().join("outside");
        std::fs::create_dir_all(outside.join("deep")).unwrap();
        // One that is made, and one that is moved to its place.
        symlink(&outside, root.join("static/out")).unwrap();
        symlink(root.join("content/notes"), root.join("other")).unwrap();
        std::fs::rename(root.join("other"), root.join("content/more")).unwrap();
        symlink("nowhere", root.join("static/broken")).unwrap();
        let links = paths(["content/more", "static/broken", "static/out"]);
        assert_eq!(reported(&mut changes).await, links);

        let expect = async |changes: &mut Changes| {
            std::fs::write(outside.join("deep/file"), "text").unwrap();
            assert_eq!(reported(changes).await, paths(["static/out/deep/file"]));
            let both = paths(["content/more/A.md", "content/notes/A.md"]);
            for name in ["content/notes/A.md", "content/more/A.md"] {
                std::fs::write(root.join(name), "text").unwrap();
                assert_eq!(reported(changes).await, both);
            }
        };
        expect(&mut changes).await;
        // The same if they are there from the start.
        let mut changes = Changes::watch(&root).unwrap();
        expect(&mut changes).await;

        std::fs::remove_file(root.join("content/more")).unwrap();
        symlink("A.md", root.join("content/notes/B.md")).unwrap();
        reported(&mut changes).await;
        std::fs::write(root.join("content/notes/A.md"), "text").unwrap();
        let both = paths(["content/notes/A.md", "content/notes/B.md"]);
        assert_eq!(reported(&mut changes).await, both);
        std::fs::remove_file(root.join("content/notes/B.md")).unwrap();
        reported(&mut changes).await;
        std::fs::write(root.join("content/notes/A.md"), "text").unwrap();
        assert_eq!(reported(&mut changes).await, paths(["content/notes/A.md"]));
    }

    /// As `ln -sf` puts them there, and some editors.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_that_is_moved_to_its_place_is_followed() {
        use std::os::unix::fs::symlink;

        let (directory, root, mut changes) = site();
        let outside = directory.path().join("outside");
        std::fs::write(&outside, "text").unwrap();
        let note = root.join("content/notes/A.md");
        for (target, name) in [
            (&note, "content/notes/B.md"),
            (&outside, "content/notes/C.md"),
        ] {
            symlink(target, root.join("new")).unwrap();
            std::fs::rename(root.join("new"), root.join(name)).unwrap();
            assert_eq!(reported(&mut changes).await, paths([name]));
            std::fs::write(target, "more").unwrap();
            assert!(reported(&mut changes).await.contains(Path::new(name)));
        }

        // A file in place of a link has nothing more to do with what that led to.
        std::fs::write(root.join("new"), "text").unwrap();
        std::fs::rename(root.join("new"), root.join("content/notes/B.md")).unwrap();
        reported(&mut changes).await;
        std::fs::write(&note, "text").unwrap();
        assert_eq!(reported(&mut changes).await, paths(["content/notes/A.md"]));
    }

    #[tokio::test]
    async fn everything_is_looked_at_once_events_are_lost() {
        let (_directory, root, mut changes) = site();
        // As if nothing had been said of this.
        changes.watcher.unwatch(&root.join("content")).unwrap();
        std::fs::create_dir(root.join("content/new")).unwrap();
        let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        changes.add(Ok(lost));
        let change = changes.next().await.unwrap();
        let roots: BTreeSet<_> = ROOTS.iter().map(PathBuf::from).collect();
        assert_eq!(change.paths, roots);
        assert!(reported(&mut changes).await.is_empty());
        std::fs::write(root.join("content/new/file"), "").unwrap();
        assert_eq!(reported(&mut changes).await, paths(["content/new/file"]));
    }

    #[tokio::test]
    async fn events_that_come_together_are_one_change() {
        let (_directory, root, mut changes) = site();
        for n in 0..50 {
            std::fs::write(root.join(format!("static/{n}")), "").unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(changes.next().await.unwrap().paths.len(), 50);
    }

    #[test]
    fn places_are_looked_at_as_often_as_they_need() {
        let mut waiting = Waiting::default();
        let place = Place::Path("content/new".into());
        let start = Instant::now();
        waiting.look_after(Happened::NewDirectory.delays(), place.clone());
        waiting.look_after(COMMITTED, Place::Head);
        let mut looks = |after: u64| {
            let change = waiting.take(start + Duration::from_millis(after));
            (change.paths.len(), change.head)
        };
        // A little later than each is due, since the clock goes on meanwhile.
        assert_eq!(looks(20), (1, false));
        assert_eq!(looks(80), (1, true));
        assert_eq!(looks(450), (0, false));
        assert_eq!(looks(600), (1, false));
        assert_eq!(looks(1100), (0, true));
        assert_eq!(looks(9999), (0, false));

        // The last event counts.
        waiting.look_after(Happened::Gone.delays(), place.clone());
        waiting.look_after(Happened::Written.delays(), place);
        assert_eq!(waiting.due.len(), 1);
    }
}
