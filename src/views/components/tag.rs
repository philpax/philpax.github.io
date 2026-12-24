use paxhtml::{Element, bumpalo::Bump, html};
use paxsite_content::Tag;

use crate::{
    components::{A, AProps},
    route::Route,
};

/// A tag as a link to its page.
pub fn tag_link<'a>(bump: &'a Bump, tag: &str) -> Element<'a> {
    html! { in bump;
        <A href={Route::Tag(tag.to_string()).url()} class={"tag-link".to_string()} style={hue_style(tag)}>
            <span class="tag-prefix" ariaHidden="true">"#"</span>
            {tag}
        </A>
    }
}

/// A tag as a plain label, for its own page's heading.
pub fn tag_label<'a>(bump: &'a Bump, tag: &str) -> Element<'a> {
    html! { in bump;
        <span class="tag-label" style={hue_style(tag)}>
            <span class="tag-prefix" ariaHidden="true">"#"</span>
            {tag}
        </span>
    }
}

/// A document's tags as a row of links.
pub fn tag_list<'a>(bump: &'a Bump, tags: &[Tag]) -> Element<'a> {
    html! { in bump;
        <ul class="tag-list">
            #{tags.iter().map(|tag| html! { in bump; <li>{tag_link(bump, tag)}</li> })}
        </ul>
    }
}

// --- Private implementation details ---

fn hue_style(tag: &str) -> String {
    format!("--tag-hue: {}", hue(tag))
}

/// A tag's hue from its first letter (`a` is 0°, `z` 360°).
fn hue(tag: &str) -> f64 {
    tag.to_lowercase()
        .chars()
        .find(char::is_ascii_lowercase)
        .map(|c| (c as u32 - 'a' as u32) as f64 / 25.0 * 360.0)
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hues_follow_the_first_letter() {
        assert_eq!(hue("ai"), 0.0);
        assert_eq!(hue("xr"), 331.2);
        assert_eq!(hue("zzz"), 360.0);
        assert_eq!(hue("3d"), 43.199999999999996);
        assert_eq!(hue("---"), 0.0);
        assert_eq!(hue("personal").to_string(), "216");
        assert_eq!(hue("meta").to_string(), "172.79999999999998");
    }
}
