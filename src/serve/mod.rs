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
use paxsite_engine::Revision;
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

/// What every connection and task shares.
struct Server {
    site: Site,
    browsers: Browsers,
    /// When this server started, which tells its pages from those of another.
    start: String,
    verbose: bool,
    /// See [`Options`].
    is_public: bool,
    /// How many queries have run since the last change.
    queries: Arc<AtomicUsize>,
    errors: Errors,
    good: LastGood,
}

/// What to call while a server runs. The tests look on through these.
struct Hooks {
    on_query: OnQuery,
    on_settled: OnSettled,
}

/// Called with each query that runs, as a part of it.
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

/// Opens the site that `io` leads to, whose root has no symlinks in it.
fn open(
    io: Arc<dyn Io>,
    options: &Options,
    hooks: Hooks,
) -> anyhow::Result<(Arc<Server>, Follower)> {
    // Before the files are looked at, so that no change falls in between.
    let changes = Changes::watch(io.root())?;
    let queries = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&queries);
    let on_query = move |query: &dyn Debug| {
        count.fetch_add(1, Ordering::Relaxed);
        (hooks.on_query)(query);
    };
    let Session {
        site,
        scanner,
        memory,
    } = Session::open(io, options.drafts, Purpose::Serve, on_query);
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

/// Answers whoever `listener` hears, and follows the files. None of the tasks ends unless
/// something is wrong, and dropping them stops the server.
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
