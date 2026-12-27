//! What `build` and `serve` have in common: they open the site with what earlier runs found out about
//! it, and leave to the next run what this one found out.

use std::{sync::Arc, time::Duration};

use paxsite_engine::{Event, Limits};

use crate::{
    cache::{self, Remembered},
    diagnostics,
    site::{HashIndex, Head, Io, KnownFiles, Scanner, Site, SiteSettings},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// To build it, with nothing else to do.
    Build,
    /// To answer browsers while it changes.
    Serve,
}

pub struct Session {
    pub site: Site,
    pub scanner: Scanner,
    pub memory: Memory,
}

impl Session {
    /// Opens the site that `io` leads to. `on_event` is called with all that the engine
    /// does.
    pub fn open(
        io: Arc<dyn Io>,
        drafts: bool,
        purpose: Purpose,
        on_event: impl Fn(Event) + Send + Sync + 'static,
    ) -> Self {
        let settings = SiteSettings {
            drafts,
            started: chrono::Utc::now(),
            whole_fonts: purpose == Purpose::Serve,
        };
        let limits = match purpose {
            Purpose::Build => Limits::all_cores(),
            Purpose::Serve => Limits::half_for_makes(),
        };
        let (site, scanner) = Site::scan(io, settings, limits, on_event);
        if site.engine().input(&Head).is_none() {
            diagnostics::warn("failed to read the date of HEAD from Git, using the current time");
        }
        let memory = Memory::recall(&site);
        Self {
            site,
            scanner,
            memory,
        }
    }
}

/// What the cache has for the next run.
pub struct Memory {
    saved: Option<Arc<KnownFiles>>,
    has_tidied: bool,
}

impl Memory {
    /// Saves what the next run can use, `hashes` among it, and deletes slow results that nothing
    /// has used for long. After the first time, only if there is something new to save. The site is
    /// fine without this, so what goes wrong is a warning.
    pub async fn tidy(&mut self, site: &Site, hashes: Arc<KnownFiles>) {
        let is_new = self.saved.as_ref() != Some(&hashes);
        if self.has_tidied && !is_new {
            return;
        }
        let (root, engine) = (site.root().to_path_buf(), site.engine().clone());
        let new = Arc::clone(&hashes);
        let tidied = site.engine().blocking(move || {
            let saved = match is_new {
                true => cache::save::<HashIndex>(&root, &new),
                false => Ok(()),
            };
            [saved, engine.prune(UNUSED)]
        });
        for error in tidied.await.into_iter().filter_map(Result::err) {
            diagnostics::warn(format!("{error:#}"));
        }
        // Last, since this can be dropped while it waits for the work.
        self.saved = Some(hashes);
        self.has_tidied = true;
    }
}

// --- Private implementation details ---

impl Remembered for HashIndex {
    const FILE: &'static str = "hashes.json";
}

impl Memory {
    /// Tells a site that has just been scanned what earlier runs found out.
    fn recall(site: &Site) -> Self {
        if let Some(hashes) = cache::load::<HashIndex>(site.root()) {
            site.engine().edit(|edit| edit.set(HashIndex, hashes));
        }
        Self {
            saved: site.engine().input(&HashIndex),
            has_tidied: false,
        }
    }
}

/// How long slow results are kept that no run has used.
const UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);
