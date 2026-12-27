//! The page at `/__graph`, which shows the nodes of the engine and which of them the last change
//! ran.

use std::{collections::BTreeMap, convert::Infallible, sync::Arc};

use axum::{
    Router,
    extract::State,
    response::{
        Html, IntoResponse, Response,
        sse::{self, Sse},
    },
    routing::get,
};
use futures_util::stream;
use paxsite_engine::NodeInfo;
use serde::Serialize;

use super::{Server, http::NO_STORE, log::Change};

pub fn router() -> Router<Arc<Server>> {
    let page = (NO_STORE, Html(include_str!("graph.html")));
    Router::new()
        .route("/__graph", get(async move || page))
        .route("/__graph/changes", get(changes))
}

// --- Private implementation details ---

/// What the page shows, as JSON.
#[derive(Serialize)]
struct Graph {
    nodes: Vec<Node>,
    /// `None` until the first.
    change: Option<LastChange>,
}

#[derive(Serialize)]
struct Node {
    id: u64,
    query: &'static str,
    /// The page has a card for each.
    module: &'static str,
    arguments: Vec<String>,
    reads: Vec<u64>,
}

#[derive(Serialize)]
struct LastChange {
    paths: Vec<String>,
    milliseconds: f64,
    /// The nodes that ran, and whether the result of each has changed.
    ran: BTreeMap<u64, bool>,
}

/// Sends the graph as it is, and again after each change. A browser lets no other site read this.
async fn changes(State(server): State<Arc<Server>>) -> Response {
    let mut changes = server.log.subscribe();
    changes.mark_changed();
    let graphs = stream::unfold((server, changes), async |(server, mut changes)| {
        changes.changed().await.ok()?;
        let change = changes.borrow_and_update().clone();
        let graph = Graph {
            nodes: server
                .site
                .engine()
                .nodes()
                .into_iter()
                .map(Node::from)
                .collect(),
            change: change.as_deref().map(LastChange::from),
        };
        let graph = serde_json::to_string(&graph).expect("a graph can be serialised");
        let event = sse::Event::default().data(graph);
        Some((Ok::<_, Infallible>(event), (server, changes)))
    });
    (NO_STORE, Sse::new(graphs)).into_response()
}

impl From<NodeInfo> for Node {
    fn from(node: NodeInfo) -> Self {
        Self {
            id: node.id,
            query: node.about.name,
            module: node.about.module,
            arguments: node.arguments,
            reads: node.reads,
        }
    }
}

impl From<&Change> for LastChange {
    fn from(change: &Change) -> Self {
        let paths = change.paths.iter().map(|path| path.display().to_string());
        let mut ran = BTreeMap::new();
        for of in &change.ran {
            // One can run twice, if the files change again meanwhile.
            *ran.entry(of.node).or_default() |= of.has_changed;
        }
        Self {
            paths: paths.collect(),
            milliseconds: change.duration.as_secs_f64() * 1000.0,
            ran,
        }
    }
}
