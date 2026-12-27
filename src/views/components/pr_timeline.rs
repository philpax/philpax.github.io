use chrono::NaiveDate;
use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::tree::{Node, plain_text};
use serde::Deserialize;

use super::{
    Component, display_date, month_day,
    pr_meta::{PrMeta, PullRequest, pr_anchor, timeline_anchor},
};
use crate::views::tree::{Loading, Rendering};

/// `<PrTimeline />`: a timeline of every pull request that the document mentions with a
/// [`PrMeta`], or nothing if there are none. Rows and mentions link to each other.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrTimeline {}

impl Component for PrTimeline {
    type Loaded = Vec<PrEntry>;

    const IS_BLOCK: bool = true;

    async fn load(&self, loading: &Loading<'_>) -> Result<Vec<PrEntry>, String> {
        let mut entries = Vec::new();
        add_entries(loading.root, &mut String::new(), &mut entries);
        Ok(entries)
    }

    fn render<'a>(
        &self,
        rendering: Rendering<'a>,
        entries: &Vec<PrEntry>,
        _: Element<'a>,
    ) -> Element<'a> {
        pr_timeline(rendering.bump, entries)
    }
}

pub struct PrEntry {
    /// See [`PullRequest::id`].
    id: String,
    /// The top-level heading that it is under.
    project: String,
    meta: PullRequest,
}

// --- Private implementation details ---

/// Adds the pull requests that are mentioned in a node. `project` is the last top-level heading
/// before it, and then the last in it.
fn add_entries(node: &Node, project: &mut String, entries: &mut Vec<PrEntry>) {
    if let Node::Heading(heading) = node
        && heading.depth == 1
    {
        *project = plain_text(node);
    }
    let children = node.children();
    for (index, child) in children.iter().enumerate() {
        let before = &children[..index];
        let before = &before[index - PrMeta::count_before(before)..];
        // The mention itself reports what is wrong with it.
        if let Node::Component(component) = child
            && component.name == "PrMeta"
            && let Ok(meta) = component.read::<PrMeta>()
            && let Ok(meta) = meta.pull_request(before)
            && let Some(id) = meta.id.clone()
        {
            entries.push(PrEntry {
                id,
                project: project.clone(),
                meta,
            });
        }
        add_entries(child, project, entries);
    }
}

fn pr_timeline<'bump>(bump: &'bump Bump, entries: &[PrEntry]) -> Element<'bump> {
    if entries.is_empty() {
        return Element::Empty;
    }

    let mut sorted: Vec<&PrEntry> = entries.iter().collect();
    sorted.sort_by_key(|e| (e.meta.start, e.meta.end));

    let timeline_start = sorted.first().unwrap().meta.start;
    let timeline_end = sorted.iter().map(|e| e.meta.end).max().unwrap();
    let total_days = ((timeline_end - timeline_start).num_days() as u32) + 1;

    // Closed PRs contributed no lines.
    let merged: Vec<&PrEntry> = entries.iter().filter(|e| !e.meta.closed).collect();
    let closed = entries.len() - merged.len();
    let total_add: u64 = merged.iter().map(|e| e.meta.add as u64).sum();
    let total_sub: u64 = merged.iter().map(|e| e.meta.sub as u64).sum();

    let rows = sorted
        .iter()
        .map(|e| pr_row(bump, e, timeline_start, total_days));

    html! { in bump;
        <figure class="timeline embed">
            <figcaption>
                {format!("timeline \u{b7} {} pull requests \u{b7} ", entries.len())}
                <span class="timeline-add">{format!("+{total_add}")}</span>
                " "
                <span class="timeline-sub">{format!("\u{2212}{total_sub}")}</span>
                {format!(" across {} merged", merged.len())}
                {(closed > 0).then(|| format!(" + {closed} closed"))}
            </figcaption>
            <div class="timeline-rows">
                #{rows}
            </div>
        </figure>
    }
}

fn pr_row<'bump>(
    bump: &'bump Bump,
    e: &PrEntry,
    t_start: NaiveDate,
    total_days: u32,
) -> Element<'bump> {
    let PullRequest {
        start,
        end,
        add,
        sub,
        closed,
        ..
    } = e.meta;
    let day_offset = (start - t_start).num_days() as u32;
    let span = (end - start).num_days() as u32 + 1;
    let left_pct = (day_offset as f32 / total_days as f32) * 100.0;
    let width_pct = ((span as f32 / total_days as f32) * 100.0).max(0.8);

    let dates = if start == end {
        display_date(start)
    } else {
        format!("{} \u{2192} {}", display_date(start), display_date(end))
    };
    let title_attr = format!(
        "{}: {} ({dates}, +{add}, \u{2212}{sub}{})",
        e.project,
        e.meta.title,
        if closed { ", closed" } else { "" }
    );
    let closed = closed.then(|| paxhtml::Attribute::new(bump, "data-closed", "true"));

    html! { in bump;
        <a id={timeline_anchor(&e.id)} href={format!("#{}", pr_anchor(&e.id))} class="timeline-row" title={title_attr} {closed}>
            <time class="timeline-date" datetime={start.to_string()}>{month_day(start)}</time>
            <span class="timeline-track" ariaHidden="true">
                <span style={format!("left: {left_pct:.2}%; width: {width_pct:.2}%;")}></span>
            </span>
            <time class="timeline-date" datetime={end.to_string()}>{month_day(end)}</time>
            <span class="timeline-add">{format!("+{add}")}</span>
            <span class="timeline-sub">{format!("\u{2212}{sub}")}</span>
            <span class="timeline-title">
                <span class="timeline-project">{format!("{}: ", e.project)}</span>
                {e.meta.title.clone()}
            </span>
        </a>
    }
}
