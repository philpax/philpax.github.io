//! `paxsite serve`: the site as it is at each moment.
//!
//! Apart from the engine, this is the only place with threads, tasks, locks and channels.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod errors;
mod follow;
mod http;
mod last_good;
mod live;
mod make;
mod shown;
#[cfg(test)]
mod tests;
mod watcher;

use std::{
    fmt::Debug,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::SystemTime,
};

use anyhow::Context as _;
use paxsite_engine::{Event, Revision};
use tokio::{net::TcpListener, task::JoinSet};

use errors::Errors;
use follow::Follower;
use last_good::LastGood;
use live::Browsers;
use watcher::Changes;

use crate::{
    session::{Purpose, Session},
    site::{Disk, Io, Site},
};

pub struct Options {
    pub port: u16,
    /// Whether to accept connections from other machines.
    pub public: bool,
    pub drafts: bool,
    /// Whether to print what each change took.
    pub verbose: bool,
}

/// Serves the site in the current directory until the process ends.
pub fn serve(options: Options) -> anyhow::Result<()> {
    tokio::runtime::Runtime::new()?.block_on(async {
        let listener = listen(&options).await?;
        let root = Path::new(".").canonicalize()?;
        let (server, follower) = open(Arc::new(Disk { root }), &options, Hooks::default())?;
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
    browsers: Browsers,
    /// When this server started. Pages from an earlier one have another start, and reload.
    start: String,
    verbose: bool,
    is_public: bool,
    /// How many queries have run since the last change.
    queries: Arc<AtomicUsize>,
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

/// Opens the site that `io` leads to. Its root must have no symlinks in it.
fn open(
    io: Arc<dyn Io>,
    options: &Options,
    hooks: Hooks,
) -> anyhow::Result<(Arc<Server>, Follower)> {
    // Before the files are scanned, so that no change in between is missed.
    let changes = Changes::watch(io.root())?;
    let queries = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&queries);
    let on_event = move |event: Event| {
        if let Event::Starts { query } = event {
            count.fetch_add(1, Ordering::Relaxed);
            (hooks.on_query)(query);
        }
    };
    let Session {
        site,
        scanner,
        memory,
    } = Session::open(io, options.drafts, Purpose::Serve, on_event);
    let started = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let server = Server {
        site,
        browsers: Browsers::default(),
        start: format!("{:x}", started.unwrap_or_default().as_nanos()),
        verbose: options.verbose,
        is_public: options.public,
        queries,
        errors: Errors::default(),
        good: LastGood::default(),
    };
    let follower = Follower {
        changes,
        scanner,
        memory,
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
