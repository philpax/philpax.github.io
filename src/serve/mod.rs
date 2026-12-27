//! `paxsite serve`: the site as it is at each moment.
//!
//! Apart from the engine, this is the only place with threads, tasks, locks and channels.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod errors;
mod follow;
mod graph;
mod http;
mod live;
mod log;
mod served;
mod shown;
#[cfg(test)]
mod tests;
mod watcher;

use std::{
    fmt::Debug,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::Path,
    sync::Arc,
    time::SystemTime,
};

use anyhow::Context as _;
use paxsite_content::{Git, Repository, Settings};
use paxsite_engine::{Disk, Event, Limits, LocalDisk, Revision};
use tokio::{net::TcpListener, task::JoinSet};

use errors::Errors;
use follow::Follower;
use live::OpenPages;
use log::Log;
use shown::LastGood;
use watcher::Changes;

use crate::site::{Fonts, Network, RealNetwork, Site};

pub struct Options {
    pub port: u16,
    /// Whether to accept connections from other machines.
    pub public: bool,
    pub drafts: bool,
    /// Whether to print each query that a change runs.
    pub verbose: bool,
}

/// Serves the site in the current directory until the process ends.
pub fn serve(options: Options) -> anyhow::Result<()> {
    tokio::runtime::Runtime::new()?.block_on(async {
        let listener = listen(&options).await?;
        let root = Path::new(".").canonicalize()?;
        let disk = Arc::new(LocalDisk { root: root.clone() });
        let repository = Arc::new(Git(root.clone()));
        let network = Arc::new(RealNetwork(root));
        let (server, follower) = open(disk, repository, network, &options, Hooks::default())?;
        println!("Serving at http://{}", listener.local_addr()?);
        println!("Hit CTRL-C to stop");
        match run(server, listener, follower).join_next().await {
            Some(ended) => ended?,
            None => Ok(()),
        }
    })
}

// --- Private implementation details ---

struct Server {
    site: Site,
    open: OpenPages,
    /// When this server started. Pages from an earlier one have another start, and reload.
    start: String,
    is_verbose: bool,
    is_public: bool,
    log: Arc<Log>,
    errors: Errors,
    good: LastGood,
}

/// Only the tests use these, to follow what a server does.
struct Hooks {
    on_query: OnQuery,
    on_settled: OnSettled,
}

/// Called from within each query that runs, so a panic in it is one of the query.
type OnQuery = Box<dyn Fn(&dyn Debug) + Send + Sync>;
/// Called with each revision once there is nothing left to do for it.
type OnSettled = Box<dyn Fn(Revision) + Send + Sync>;

impl Default for Hooks {
    fn default() -> Self {
        Self {
            on_query: Box::new(|_| {}),
            on_settled: Box::new(|_| {}),
        }
    }
}

async fn listen(options: &Options) -> anyhow::Result<TcpListener> {
    let interface = match options.public {
        true => Ipv4Addr::UNSPECIFIED,
        false => Ipv4Addr::LOCALHOST,
    };
    let address = SocketAddr::new(IpAddr::V4(interface), options.port);
    TcpListener::bind(address)
        .await
        .with_context(|| format!("failed to listen at {address}"))
}

/// The root of `disk` must have no symlinks in it.
fn open(
    disk: Arc<dyn Disk>,
    repository: Arc<dyn Repository>,
    network: Arc<dyn Network>,
    options: &Options,
    hooks: Hooks,
) -> anyhow::Result<(Arc<Server>, Follower)> {
    // Before any file is read, so that no change is missed.
    let changes = Changes::watch(disk.root())?;
    let log = Arc::new(Log::default());
    let events = Arc::clone(&log);
    let on_event = move |event: Event| {
        events.event(&event);
        if let Event::Starts { query } = event {
            (hooks.on_query)(query);
        }
    };
    let settings = Settings {
        drafts: options.drafts,
        started: chrono::Utc::now(),
        repository,
    };
    // An edit then only waits for the page that it changes, and not for all of them.
    let fonts = Fonts { are_whole: true };
    let site = Site::new(
        disk,
        network,
        settings,
        fonts,
        Limits::half_for_makes(),
        on_event,
    );
    let started = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let server = Server {
        site,
        open: OpenPages::default(),
        start: format!("{:x}", started.unwrap_or_default().as_nanos()),
        is_verbose: options.verbose,
        is_public: options.public,
        log,
        errors: Errors::default(),
        good: LastGood::default(),
    };
    let follower = Follower {
        changes,
        on_settled: hooks.on_settled,
    };
    Ok((Arc::new(server), follower))
}

/// Answers requests and follows the files. The tasks only end after an error, and dropping them
/// stops the server.
fn run(
    server: Arc<Server>,
    listener: TcpListener,
    follower: Follower,
) -> JoinSet<anyhow::Result<()>> {
    let mut tasks = JoinSet::new();
    let router = http::router(Arc::clone(&server));
    tasks.spawn(async move { Ok(axum::serve(listener, router).await?) });
    tasks.spawn(async move { server.follow(follower).await });
    tasks
}
