//! What `build`, `check` and `serve` have in common: they open the site with what earlier runs found
//! out about it, choose the fonts that its stylesheet names, and leave to the next run what this one
//! found out.

mod fonts;

use std::{fmt::Debug, path::Path, sync::Arc, time::Duration};

use paxsite_engine::Limits;

use crate::{
    cache::{self, Remembered},
    diagnostics,
    fonts::Font,
    site::{FontCut, HashIndex, Head, Io, KnownFiles, Scanner, Site, SiteSettings},
};

pub use fonts::{NewFonts, outputs_with_exact_fonts, recut};

/// What a site is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// To build or check it, with nothing else to do. The fonts of an earlier run are left alone,
    /// or what is built would depend on the cache.
    Build,
    /// To answer browsers while it changes. The fonts of an earlier run are close enough to show
    /// pages with, until those have been looked at.
    Serve,
}

/// A site that has been opened.
pub struct Session {
    pub site: Site,
    pub scanner: Scanner,
    pub memory: Memory,
}

impl Session {
    /// Opens the site that `io` leads to. `on_query` is called with each query that runs.
    pub fn open(
        io: Arc<dyn Io>,
        drafts: bool,
        purpose: Purpose,
        on_query: impl Fn(&dyn Debug) + Send + Sync + 'static,
    ) -> Self {
        let settings = SiteSettings {
            drafts,
            started: chrono::Utc::now(),
        };
        let limits = match purpose {
            Purpose::Build => Limits::all_cores(),
            Purpose::Serve => Limits::half_for_makes(),
        };
        let (site, scanner) = Site::scan(io, settings, limits, move |query| on_query(query));
        if site.engine().input(&Head).is_none() {
            diagnostics::warn("failed to read the date of HEAD from Git, using the current time");
        }
        let memory = Memory::recall(&site, purpose);
        Self {
            site,
            scanner,
            memory,
        }
    }
}

/// What the cache has for the next run.
pub struct Memory {
    purpose: Purpose,
    saved: Facts,
    has_tidied: bool,
}

impl Memory {
    /// Saves what the next run can use, `hashes` among it, and deletes slow results that nothing
    /// has used for long. After the first time, only if there is something new to save. The site is
    /// fine without this, so what goes wrong is a warning.
    pub async fn tidy(&mut self, site: &Site, hashes: Arc<KnownFiles>) {
        let now = Facts {
            hashes: Some(hashes),
            fonts: match self.purpose {
                Purpose::Build => None,
                Purpose::Serve => site.engine().input(&FontCut),
            },
        };
        if self.has_tidied && self.saved == now {
            return;
        }
        let (root, engine) = (site.root().to_path_buf(), site.engine().clone());
        let (saved, new) = (self.saved.clone(), now.clone());
        let tidied = site.engine().blocking(move || {
            [
                save_if_new::<HashIndex>(&root, new.hashes.as_deref(), saved.hashes.as_deref()),
                save_if_new::<FontCut>(&root, new.fonts.as_deref(), saved.fonts.as_deref()),
                engine.prune(UNUSED),
            ]
        });
        for error in tidied.await.into_iter().filter_map(Result::err) {
            diagnostics::warn(format!("{error:#}"));
        }
        // Only now, since whoever waits for this can give up on it.
        self.saved = now;
        self.has_tidied = true;
    }
}

// --- Private implementation details ---

impl Remembered for HashIndex {
    const FILE: &'static str = "hashes.json";
}

/// Only the server's. A build never sees it.
impl Remembered for FontCut {
    const FILE: &'static str = "fonts.json";
}

#[derive(Clone, Default, PartialEq)]
struct Facts {
    hashes: Option<Arc<KnownFiles>>,
    fonts: Option<Arc<Vec<Font>>>,
}

impl Memory {
    /// Tells a site that has just been scanned what earlier runs found out.
    fn recall(site: &Site, purpose: Purpose) -> Self {
        let hashes = cache::load::<HashIndex>(site.root());
        let fonts = match purpose {
            Purpose::Build => None,
            Purpose::Serve => cache::load::<FontCut>(site.root()),
        };
        site.engine().edit(|edit| {
            if let Some(hashes) = hashes {
                edit.set(HashIndex, hashes);
            }
            if let Some(fonts) = fonts {
                edit.set(FontCut, fonts);
            }
        });
        Self {
            purpose,
            saved: Facts {
                hashes: site.engine().input(&HashIndex),
                fonts: site.engine().input(&FontCut),
            },
            has_tidied: false,
        }
    }
}

/// How long slow results are kept that no run has used.
const UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);

fn save_if_new<I: Remembered<Value: PartialEq>>(
    root: &Path,
    now: Option<&I::Value>,
    saved: Option<&I::Value>,
) -> anyhow::Result<()> {
    match now {
        Some(now) if saved != Some(now) => cache::save::<I>(root, now),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use paxsite_engine::Source;
    use paxsite_testing::TestDir;

    use super::*;
    use crate::site::Disk;

    #[tokio::test]
    async fn only_the_server_shares_fonts_with_other_runs() {
        let directory = TestDir::new("session");
        let open = |purpose| {
            let root = directory.path().to_path_buf();
            Session::open(Arc::new(Disk { root }), true, purpose, |_| {})
        };
        let cut = |session: &Session| session.site.engine().input(&FontCut);
        let leave = async |purpose, characters: &str| {
            let mut session = open(purpose);
            let font = Font {
                face: "figtree".into(),
                source: Source {
                    path: "figtree.ttf".into(),
                    hash: "1".into(),
                },
                axes: vec![],
                characters: characters.into(),
            };
            let engine = session.site.engine();
            engine.edit(|edit| edit.set(FontCut, vec![font]));
            let cut = cut(&session);
            session.memory.tidy(&session.site, Arc::default()).await;
            cut
        };

        let served = leave(Purpose::Serve, "abc").await;
        assert!(served.is_some());
        assert_eq!(cut(&open(Purpose::Serve)), served);
        assert_eq!(cut(&open(Purpose::Build)), None);
        leave(Purpose::Build, "ab").await;
        assert_eq!(cut(&open(Purpose::Serve)), served);
    }
}
