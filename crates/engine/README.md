# paxsite-engine

Runs a program as a graph of async queries over versioned inputs, and runs again only what an edit affects. The site is built on it, but it knows nothing about the site. The crate's documentation in `src/lib.rs` has a complete example.

- An **input** is a value the program is given, such as the time a file changed. `Engine::edit` sets inputs.
- A **query** computes a value from inputs and other queries, such as the HTML of a page. `Engine::get` asks for one.
- A **make** is slow work whose result is kept as a file, such as a resized image. `Engine::make` asks for that file. An `Artifact` holds a make of any kind, for code that treats them all alike.

## What it guarantees

- **Results are right.** What `get` returns was computed from a single revision of the inputs, one at least as new as the newest when it was called. It is what running everything from nothing would give.
- **Edits never wait.** `edit` returns without waiting for running queries or makes. Queries for the old revision stop at their next `await`, and whoever asked for them gets the answer for the new one.
- **Queries that are asked for together run together**, on as many cores as there are. Two requests for one query share a run.
- **An equal result stops the change.** If a query runs again and gives what it gave before, nothing that reads it runs.
- **A panic is an error for whoever asked**, and leaves the engine usable. The query runs again on the next request.
- **Makes are done once** for each value and version of the code. An edit neither stops one nor waits for it. `prune` deletes old files, and only below `artifacts/` in the cache directory.

## How it works

Each edit that changes something creates a revision: an immutable copy of the inputs, which shares what didn't change. For each query, a node keeps the newest value, what the query read, the revision in which the value last changed and the one in which it was last known to be right.

When a query is asked for, its node is checked first. If nothing that it read has changed since it was last right, its value still is. That check goes down through the graph, runs nothing, and visits each node once per revision. Only if something did change does the query run, as a task of its own. Reads are checked in the order they were made, so a query is not run for a reader that would no longer ask for it.

A result is only kept if its revision is still the newest. Work for a superseded revision is thrown away even if it looks right, because it could rest on something that was thrown away itself.

`collect(revision)` forgets every node that wasn't asked for in that revision. Nothing else limits the size of the graph, so a long-running program has to ask for all that it wants to keep, and then call it.

## Writing a query

- **Read everything through `Cx`.** The clock, the environment, the file system and anything global are invisible to the engine, and a query that reads one goes stale. What `cx.io()` reaches must be covered by an input that changes with it.
- **List what it reads** in its level: `const LEVEL: Level = Level::above(&[Title::LEVEL, Body::LEVEL]);`. A query can only read those of a lower level, which rules out cycles. If one that isn't lower is missing from the list, the program doesn't build. Only a build or a test finds that, not `cargo check` or Clippy. A function that reads for several queries has a level of its own, which they list. A query that reads only inputs needs none.
- **Ask for things together.** Use `cx.all` for many of one kind, and `join!` for different ones. A loop that awaits each in turn runs one at a time, and is checked one at a time after every edit.
- **Return as little as the readers need.** A page that reads a whole document runs again whenever the document changes. One that reads its title doesn't.
- **Make the output deterministic.** The order of a `HashMap` differs between runs, so an equal result would look like a change.
- **Put short blocking work in `cx.blocking`**, and slow work in a `Make`. A `Make` depends on its value alone, so each file that it reads has to be in the value, as a `Source`. That has the file's hash, and checks it when it is read.
