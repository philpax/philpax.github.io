//! `paxsite serve`: the site as it is at each moment.
//!
//! Apart from the engine, this is the only place with threads, tasks, locks and channels.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod errors;
mod follow;
mod http;
mod live;
#[cfg(test)]
mod tests;
mod watcher;

use std::{
    fmt::Debug,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::SystemTime,
};

use anyhow::Context as _;
use parking_lot::Mutex;
use paxsite_engine::Revision;
use tokio::{net::TcpListener, sync::watch, task::JoinSet};

use errors::{Errors, LastGood};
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
        let root = Path::new(".").canonicalize()?;
        let io = Arc::new(Disk { root: root.clone() });
        let mut running = start(&root, io, options).await?;
        println!("Serving at http://{}", running.address);
        println!("Hit CTRL-C to stop");
        match running.tasks.join_next().await {
            Some(ended) => ended?,
            None => Ok(()),
        }
    })
}

// --- Private implementation details ---

/// What every connection and task shares.
struct Server {
    /// The site's root.
    root: PathBuf,
    site: Site,
    browsers: Browsers,
    /// When this server started, which tells its pages from those of another.
    start: String,
    verbose: bool,
    /// See [`Options`].
    is_public: bool,
    /// How many queries have run since the last change.
    queries: Arc<AtomicUsize>,
    errors: Mutex<Errors>,
    good: Mutex<LastGood>,
    /// The newest revision with nothing left to do.
    settled: watch::Sender<Option<Revision>>,
}

/// A server that has started. Dropping this stops it.
struct Running {
    address: SocketAddr,
    #[cfg_attr(not(test), expect(dead_code, reason = "tests look inside"))]
    server: Arc<Server>,
    /// None of these ends unless something is wrong.
    tasks: JoinSet<anyhow::Result<()>>,
}

async fn start(root: &Path, io: Arc<dyn Io>, options: Options) -> anyhow::Result<Running> {
    let interface = match options.public {
        true => Ipv4Addr::UNSPECIFIED,
        false => Ipv4Addr::LOCALHOST,
    };
    let address = SocketAddr::new(IpAddr::V4(interface), options.port);
    let listener = TcpListener::bind(address)
        .await
        .with_context(|| format!("failed to listen at {address}"))?;

    // Before the files are looked at, so that no change falls in between.
    let changes = Changes::watch(root)?;
    let queries = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&queries);
    let count = move |_query: &dyn Debug| {
        count.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        tests::on_query(_query);
    };
    let started = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let Session {
        site,
        scanner,
        memory,
    } = Session::open(io, options.drafts, Purpose::Serve, count);
    let server = Arc::new(Server {
        root: root.to_path_buf(),
        site,
        browsers: Browsers::default(),
        start: format!("{:x}", started.unwrap_or_default().as_nanos()),
        verbose: options.verbose,
        is_public: options.public,
        queries,
        errors: Mutex::default(),
        good: Mutex::default(),
        settled: watch::Sender::new(None),
    });
    let mut tasks = JoinSet::new();
    let address = listener.local_addr()?;
    let router = http::router(Arc::clone(&server));
    tasks.spawn(async move { Ok(axum::serve(listener, router).await?) });
    let follower = Arc::clone(&server);
    tasks.spawn(async move { follower.follow(changes, scanner, memory).await });
    Ok(Running {
        address,
        server,
        tasks,
    })
}
