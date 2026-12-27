//! Follows the files, and brings the site up to date after each change.

use std::{collections::BTreeSet, path::PathBuf, time::Duration};

use futures_util::future::join_all;
use paxsite_atproto::bluesky::MissingPost;
use paxsite_content::Location;
use paxsite_engine::Make as _;
use paxsite_images::icon::Icon;
use tokio::{
    task::{JoinHandle, spawn_blocking},
    time::sleep,
};

use super::{OnSettled, Server, watcher::Changes};
use crate::{
    gardens::Garden,
    site::{Output, everything, outputs},
};

/// What belongs to the one task that follows the files. Nothing else tells the graph of changes.
pub struct Follower {
    pub changes: Changes,
    pub on_settled: OnSettled,
}

impl Server {
    /// Brings everything up to date after each change, for as long as the server runs.
    pub async fn follow(&self, follower: Follower) -> anyhow::Result<()> {
        let Follower {
            mut changes,
            on_settled,
        } = follower;
        let mut fetch: Option<Fetch> = None;
        // The posts not to fetch again, whether or not that worked, until a document beside them is
        // saved.
        let mut asked = BTreeSet::new();
        loop {
            let may_fetch = fetch.is_none();
            // The next change drops the work that is still to be done for the last one.
            tokio::select! {
                paths = changes.next() => {
                    let paths = paths?;
                    // Only documents count, since fetching writes other files beside them.
                    let documents = paths.iter().filter(|path| Location::of(path).is_some());
                    let saved: BTreeSet<_> = documents.filter_map(|path| path.parent()).collect();
                    asked.retain(|missing: &MissingPost| !saved.contains(&*missing.post.directory));
                    self.change(paths);
                }
                fetched = finish(&mut fetch) => if let Some(fetch) = fetch.take() {
                    let error = fetched.as_ref().err().map(|error| format!("{error:#}"));
                    self.errors.post_fetched(fetch.post, error);
                    self.change(fetched.unwrap_or_default());
                },
                missing = self.catch_up(may_fetch, &asked, &on_settled) => {
                    asked.insert(missing.clone());
                    let (network, post) = (self.site.network().clone(), missing.post.clone());
                    fetch = Some(Fetch {
                        post: missing,
                        // A task of its own, so that no change stops it.
                        task: spawn_blocking(move || network.archive_post(&post)),
                    });
                }
            }
        }
    }

    /// Tells the graph of a change.
    fn change(&self, paths: impl IntoIterator<Item = PathBuf>) {
        self.log.change(self.site.engine(), paths);
    }

    /// Does everything that a change calls for, the most urgent first, and then waits for ever.
    /// Returns only if there is a post to fetch. `asked` are those not to fetch again.
    async fn catch_up(
        &self,
        may_fetch: bool,
        asked: &BTreeSet<MissingPost>,
        on_settled: &OnSettled,
    ) -> MissingPost {
        // The pages that are open come first. Each reloads as soon as it is ready.
        join_all(self.open.paths().iter().map(|path| self.page_at(path))).await;
        let missing = self.check_site().await;
        if let Some(change) = self.log.end() {
            change.print(self.is_verbose);
        }
        if may_fetch && let Some(missing) = missing.into_iter().find(|post| !asked.contains(post)) {
            return missing;
        }
        on_settled(self.site.engine().revision());
        // Only once nothing has changed for a while.
        sleep(Duration::from_secs(1)).await;
        self.site.tidy().await;
        std::future::pending().await
    }

    /// Brings the rest of the site up to date, and tells its errors. Gives the posts to fetch.
    async fn check_site(&self) -> BTreeSet<MissingPost> {
        let engine = self.site.engine();
        let problems = self.site.problems(everything()).await;
        let missing = self.site.missing_posts().await;
        let outputs = engine.get(outputs()).await.unwrap_or_default();
        // Everything that is still of use has now been asked for: by this, or for the pages that
        // are open.
        engine.collect(engine.revision());
        self.errors.checked(problems, &outputs, &missing);
        self.keep_good_versions(&outputs).await;

        // Every page shows these, and a garden takes a while to grow. `make` tells what fails.
        let on_every_page = [Icon::KIND, Garden::KIND];
        let makes = outputs.iter().filter_map(|(path, output)| match output {
            Output::Made(artifact) if on_every_page.contains(&artifact.kind()) => {
                Some(self.make(path, artifact))
            }
            _ => None,
        });
        join_all(makes).await;
        missing
    }
}

// --- Private implementation details ---

/// A Bluesky post that is being fetched. Only one is at a time, since posts by one author share the
/// file of their picture.
struct Fetch {
    post: MissingPost,
    /// Gives the files that it wrote.
    task: JoinHandle<anyhow::Result<Vec<PathBuf>>>,
}

/// Waits until the post has been fetched, for ever if there is none.
async fn finish(fetch: &mut Option<Fetch>) -> anyhow::Result<Vec<PathBuf>> {
    let Some(fetch) = fetch else {
        return std::future::pending().await;
    };
    let fetched = (&mut fetch.task).await;
    fetched.unwrap_or_else(|panicked| Err(panicked.into()))
}
