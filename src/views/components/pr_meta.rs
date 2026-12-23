use paxhtml::{bumpalo::Bump, html};

use super::{display_date, parse_date};

pub struct PrMetaProps {
    pub date: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    pub add: u32,
    pub sub: u32,
    pub closed: bool,
    pub tl_id: Option<String>,
}

/// Dates and diff stats following a pull request link; links to the PR's timeline row if it has one.
pub fn pr_meta<'bump>(
    bump: &'bump Bump,
    props: PrMetaProps,
) -> Result<paxhtml::Element<'bump>, String> {
    let date = |date: &str| {
        let parsed = parse_date(date)?;
        Ok::<_, String>(html! { in bump; <time datetime={date}>{display_date(parsed)}</time> })
    };
    let when = match (&props.start, &props.end, &props.date) {
        (Some(start), Some(end), _) => {
            if parse_date(end)? < parse_date(start)? {
                return Err(format!(
                    "<PrMeta> ends on {end}, before it starts on {start}"
                ));
            }
            let (start, end) = (date(start)?, date(end)?);
            html! { in bump;
                <>
                    {start}
                    <span ariaHidden="true">" \u{2013} "</span>
                    {end}
                </>
            }
        }
        (_, _, Some(on)) => date(on)?,
        _ => {
            return Err(
                "<PrMeta> requires either 'date' or 'start' and 'end' attributes".to_string(),
            );
        }
    };

    let inner = html! { in bump;
        <>
            {when}
            ", "
            <span class="prmeta-add">{format!("+{}", props.add)}</span>
            " "
            <span class="prmeta-sub">{format!("\u{2212}{}", props.sub)}</span>
            {props.closed.then(|| html! { in bump; ", closed" })}
        </>
    };

    let body = match props.tl_id {
        Some(id) => html! { in bump;
            <a href={format!("#{id}")} title="Jump to timeline entry">{inner}</a>
        },
        None => inner,
    };

    Ok(html! { in bump;
        <span class="prmeta">"("{body}")"</span>
    })
}
