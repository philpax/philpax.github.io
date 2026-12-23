//! `paxsite serve`: the site as it is at each moment.
//!
//! Apart from the engine, this is the only place with threads, tasks, locks and channels.

mod http;
#[cfg(test)]
mod tests;

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use paxsite_engine::Limits;
use tokio::{net::TcpListener, task::JoinSet};

use crate::{
    build::scan,
    site::{Disk, Io, Site},
};

pub struct Options {
    pub port: u16,
    /// Whether to accept connections from other machines.
    pub public: bool,
    pub drafts: bool,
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

    let server = Arc::new(Server {
        root: root.to_path_buf(),
        site: scan(root, io, options.drafts, Limits::half_for_makes(), |_| {}),
    });
    let mut tasks = JoinSet::new();
    let address = listener.local_addr()?;
    let router = http::router(Arc::clone(&server));
    tasks.spawn(async move { Ok(axum::serve(listener, router).await?) });
    Ok(Running {
        address,
        server,
        tasks,
    })
}
