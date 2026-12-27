use paxhtml::{DefaultIn, bumpalo::Bump};
use paxsite_content::{CONFIG, SectionId};

/// The attribute that gives a link the colour and the icon of the section that it leads to, by the
/// start of its path. `None` for anything else, including external links. Of the sections, only
/// those in the navigation have links that look like them.
pub fn data_to<'a>(bump: &'a Bump, href: &str) -> Option<paxhtml::Attribute<'a>> {
    let name = destination(href)?.name;
    Some(paxhtml::Attribute::new(bump, "data-to", name))
}

pub struct AProps<'bump> {
    pub href: String,
    pub class: Option<String>,
    pub style: Option<String>,
    pub title: Option<String>,
    /// Sets `aria-current="page"`.
    pub current: bool,
    pub children: Option<paxhtml::Element<'bump>>,
}
impl DefaultIn<'_> for AProps<'_> {
    fn default_in(_bump: &Bump) -> Self {
        Self {
            href: String::new(),
            class: None,
            style: None,
            title: None,
            current: false,
            children: None,
        }
    }
}

/// A link to a section looks like it, and an external one opens in a new tab.
#[allow(non_snake_case)]
pub fn A<'bump>(bump: &'bump Bump, props: AProps<'bump>) -> paxhtml::Element<'bump> {
    let external = is_external(&props.href);
    let attrs = [
        props
            .class
            .map(|class| paxhtml::Attribute::new(bump, "class", &class)),
        data_to(bump, &props.href),
        props
            .style
            .map(|style| paxhtml::Attribute::new(bump, "style", &style)),
        props
            .title
            .map(|title| paxhtml::Attribute::new(bump, "title", &title)),
        props
            .current
            .then(|| paxhtml::Attribute::new(bump, "aria-current", "page")),
        external.then(|| paxhtml::Attribute::new(bump, "target", "_blank")),
        external.then(|| paxhtml::Attribute::new(bump, "rel", "noopener noreferrer")),
    ];

    paxhtml::html! { in bump;
        <a href={props.href} {attrs.into_iter().flatten()}>
            {props.children.unwrap_or(paxhtml::Element::Empty)}
        </a>
    }
}

pub fn link_or_text<'a>(bump: &'a Bump, href: Option<&str>, text: &str) -> paxhtml::Element<'a> {
    match href {
        Some(href) => paxhtml::html! { in bump; <A href={href.to_string()}>{text}</A> },
        None => paxhtml::html! { in bump; {text} },
    }
}

// --- Private implementation details ---

fn destination(href: &str) -> Option<SectionId> {
    let name = href.strip_prefix('/')?.split('/').next()?;
    let mut sections = CONFIG.sections().filter(|section| section.in_nav);
    sections.find(|section| section.name == name)
}

fn is_external(href: &str) -> bool {
    href.starts_with("http:") || href.starts_with("https:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_look_like_their_section() {
        for (href, expected) in [
            ("/blog/", "blog"),
            ("/blog/hello-again/", "blog"),
            ("/updates/", "updates"),
            ("/notes/ai/", "notes"),
            ("/tags/xr/", "tags"),
        ] {
            assert_eq!(destination(href), Some(SectionId::named(expected)));
        }
        for href in ["/credits/", "/", "https://example.com/blog/", "#fn-1"] {
            assert_eq!(destination(href), None);
        }
    }
}
