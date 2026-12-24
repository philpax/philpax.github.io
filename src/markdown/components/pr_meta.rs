use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::md::PrMeta;

use crate::components::{month_day_date, month_day_date_range};

/// The link to a pull request and what is said about it, which its row in the timeline leads to.
pub fn pr_mention<'bump>(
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
pub fn pr_meta<'bump>(bump: &'bump Bump, meta: &PrMeta, id: Option<&str>) -> Element<'bump> {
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

/// The anchor of a pull request where it is mentioned.
pub fn pr_anchor(id: &str) -> String {
    format!("pr-{id}")
}

/// The anchor of its row in the timeline.
pub fn timeline_anchor(id: &str) -> String {
    format!("tl-{id}")
}
