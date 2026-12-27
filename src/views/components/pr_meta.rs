use chrono::NaiveDate;
use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::tree::{Link, Node, plain_text};
use serde::Deserialize;

use super::{Component, month_day_date, month_day_date_range};
use crate::views::tree::{Loading, Rendering};

/// `<PrMeta date="2025-11-06" add=128 sub=1 />`: what a pull request changed, and when. It can have
/// a `start` and an `end` in place of the date. If it follows a link to a pull request on GitHub,
/// it is a mention of that, which `<PrTimeline />` lists.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrMeta {
    date: Option<NaiveDate>,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    #[serde(default)]
    add: u32,
    #[serde(default)]
    sub: u32,
    #[serde(default)]
    closed: bool,
}

/// What a [`PrMeta`] says.
#[derive(Debug, Clone, PartialEq)]
pub struct PullRequest {
    /// Its owner, repository and number, such as `philpax-blackbird-12`. `None` if nothing before
    /// the tag leads to a pull request.
    pub id: Option<String>,
    /// The text of the link to it.
    pub title: String,
    pub start: NaiveDate,
    /// Not before `start`, and the same for one that took a day.
    pub end: NaiveDate,
    pub add: u32,
    pub sub: u32,
    pub closed: bool,
}

impl Component for PrMeta {
    type Loaded = PullRequest;

    const IS_BLOCK: bool = false;

    /// The link to the pull request, and any space and footnotes between it and the tag.
    fn count_before(before: &[Node]) -> usize {
        let is_between = |node: &&Node| match node {
            Node::Text(text) => text.value.chars().all(char::is_whitespace),
            Node::FootnoteReference(_) => true,
            _ => false,
        };
        let between = before.iter().rev().take_while(is_between).count();
        let link = before.iter().rev().nth(between);
        match link.and_then(pull_request_id) {
            Some(_) => between + 1,
            None => 0,
        }
    }

    async fn load(&self, loading: &Loading<'_>) -> Result<PullRequest, String> {
        self.pull_request(loading.before)
    }

    fn render<'a>(
        &self,
        Rendering { bump, is_entry }: Rendering<'a>,
        pull_request: &PullRequest,
        link: Element<'a>,
    ) -> Element<'a> {
        match pull_request.id.as_deref().filter(|_| !is_entry) {
            Some(id) => pr_mention(bump, id, link, pr_meta(bump, pull_request, Some(id))),
            None => html! { in bump; <>{link}{pr_meta(bump, pull_request, None)}</> },
        }
    }
}

impl PrMeta {
    /// `before` are the nodes that belong to it.
    pub fn pull_request(&self, before: &[Node]) -> Result<PullRequest, String> {
        let (start, end) = match (self.date, self.start, self.end) {
            (Some(date), None, None) => (date, date),
            (None, Some(start), Some(end)) => (start, end),
            _ => {
                return Err(
                    "<PrMeta> requires either 'date' or 'start' and 'end' attributes".to_string(),
                );
            }
        };
        if end < start {
            return Err(format!(
                "<PrMeta> ends on {end}, before it starts on {start}"
            ));
        }
        Ok(PullRequest {
            id: before.first().and_then(pull_request_id),
            title: before.first().map(plain_text).unwrap_or_default(),
            start,
            end,
            add: self.add,
            sub: self.sub,
            closed: self.closed,
        })
    }
}

/// The anchor of the mention of a pull request.
pub fn pr_anchor(id: &str) -> String {
    format!("pr-{id}")
}

/// The anchor of its row in the timeline.
pub fn timeline_anchor(id: &str) -> String {
    format!("tl-{id}")
}

// --- Private implementation details ---

/// `https://github.com/owner/repo/pull/123` → `owner-repo-123`
fn pull_request_id(node: &Node) -> Option<String> {
    let Node::Link(Link { url, .. }) = node else {
        return None;
    };
    let mut parts = url.strip_prefix("https://github.com/")?.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    if parts.next()? != "pull" {
        return None;
    }
    let number = parts.next()?;
    let end = number
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(number.len());
    (end > 0).then(|| format!("{owner}-{repo}-{}", &number[..end]))
}

/// A mention of a pull request, which its row in the timeline links to.
fn pr_mention<'bump>(
    bump: &'bump Bump,
    id: &str,
    link: Element<'bump>,
    meta: Element<'bump>,
) -> Element<'bump> {
    html! { in bump;
        <span class="pr-mention" id={pr_anchor(id)}>{link}{meta}</span>
    }
}

/// Dates and diff stats of a pull request, linking to its row in the timeline if `id` is given.
fn pr_meta<'bump>(bump: &'bump Bump, meta: &PullRequest, id: Option<&str>) -> Element<'bump> {
    let when = match meta.start == meta.end {
        true => month_day_date(bump, meta.start, false),
        false => month_day_date_range(bump, meta.start, meta.end, false),
    };
    let inner = html! { in bump;
        <>
            {when}
            ", "
            <span class="prmeta-add">{format!("+{}", meta.add)}</span>
            " "
            <span class="prmeta-sub">{format!("\u{2212}{}", meta.sub)}</span>
            {meta.closed.then(|| html! { in bump; ", closed" })}
        </>
    };
    let body = match id {
        Some(id) => html! { in bump;
            <a href={format!("#{}", timeline_anchor(id))} title="Jump to timeline entry">{inner}</a>
        },
        None => inner,
    };
    html! { in bump;
        <span class="prmeta">"("{body}")"</span>
    }
}
