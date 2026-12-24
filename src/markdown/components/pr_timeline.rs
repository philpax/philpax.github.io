use chrono::NaiveDate;
use paxhtml::{bumpalo::Bump, html};
use paxsite_content::md::{Component, Node, PrMeta, plain_text};

use super::pr_meta::{pr_anchor, timeline_anchor};
use crate::components::{display_date, month_day};

/// A timeline of every pull request the document at `root` mentions: a bar per PR over its span,
/// with dates, diff, project and title. Rows and prose mentions link to each other.
pub fn pr_timeline<'bump>(bump: &'bump Bump, root: &Node) -> paxhtml::Element<'bump> {
    let entries = entries(root);
    if entries.is_empty() {
        return paxhtml::Element::Empty;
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

// --- Private implementation details ---

/// A pull request that a document mentions.
struct PrEntry {
    id: String,
    title: String,
    /// The top-level heading that it is under.
    project: String,
    meta: PrMeta,
}

/// Every pull request that is mentioned under `root`, in order.
fn entries(root: &Node) -> Vec<PrEntry> {
    let mut entries = Vec::new();
    let mut project = String::new();
    for node in root.descendants() {
        match node {
            Node::Heading(heading) if heading.depth == 1 => project = plain_text(node),
            Node::Component(Component::PullRequest { id, children, meta }) => {
                let link = children.first();
                entries.push(PrEntry {
                    id: id.clone(),
                    title: link.map(plain_text).unwrap_or_default(),
                    project: project.clone(),
                    meta: meta.clone(),
                });
            }
            _ => {}
        }
    }
    entries
}

fn pr_row<'bump>(
    bump: &'bump Bump,
    e: &PrEntry,
    t_start: NaiveDate,
    total_days: u32,
) -> paxhtml::Element<'bump> {
    let PrMeta {
        start,
        end,
        add,
        sub,
        closed,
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
        e.title,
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
                {e.title.clone()}
            </span>
        </a>
    }
}
