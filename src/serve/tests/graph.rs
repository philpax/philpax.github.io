//! What the graph page is sent.

use serde_json::Value;

use super::*;

/// The next event in a stream of them.
async fn next(events: &mut reqwest::Response) -> Value {
    let mut event = Vec::new();
    while !event.ends_with(b"\n\n") {
        let chunk = timeout(Duration::from_secs(60), events.chunk()).await;
        event.extend(chunk.expect("there is no event").unwrap().unwrap());
    }
    let event = String::from_utf8(event).unwrap();
    serde_json::from_str(event.strip_prefix("data: ").unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_graph_follows_each_change() {
    let server = TestServer::start().await;
    assert!(server.text("/__graph").await.contains("/__graph/changes"));

    let mut events = server.get("/__graph/changes").await;
    let graph = next(&mut events).await;
    assert_eq!(graph["change"], Value::Null);

    server.replace(ENGINE, "There are some.", "There are three.");
    let graph = next(&mut events).await;
    let change = &graph["change"];
    assert_eq!(change["paths"], serde_json::json!([ENGINE]));
    let nodes = graph["nodes"].as_array().unwrap();
    let has_changed = |query: &str| {
        let argument = |node: &Value| node["arguments"][0].as_str().unwrap_or("").to_string();
        let node = nodes
            .iter()
            .find(|node| node["query"] == query && argument(node).contains(ENGINE));
        change["ran"].get(node.unwrap()["id"].to_string())
    };
    assert_eq!(has_changed("rendered page"), Some(&Value::Bool(true)));
    // This stops the change from reaching the pages that only mention the note.
    assert_eq!(has_changed("declared"), Some(&Value::Bool(false)));
    assert_eq!(has_changed("document tags"), None);
    let page = nodes.iter().find(|node| node["query"] == "rendered page");
    assert!(!page.unwrap()["reads"].as_array().unwrap().is_empty());
}
