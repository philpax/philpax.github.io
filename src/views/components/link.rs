use paxhtml::{DefaultIn, bumpalo::Bump};
use paxsite_content::CONFIG;

/// The class that colours a link, by the section that its path starts with. `None` for anything
/// else, including external links.
pub fn destination_class(href: &str) -> Option<String> {
    let directory = href.strip_prefix('/')?.split('/').next()?;
    let mut sections = CONFIG.sections().filter(|section| section.in_nav);
    let section = sections.find(|section| section.name == directory)?;
    Some(format!("link-{}", section.name))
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

/// An internal link carries its destination class; an external one opens in a new tab.
#[allow(non_snake_case)]
pub fn A<'bump>(bump: &'bump Bump, props: AProps<'bump>) -> paxhtml::Element<'bump> {
    let external = is_external(&props.href);
    let class = [props.class, destination_class(&props.href)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");

    let attrs = [
        (!class.is_empty()).then(|| paxhtml::Attribute::new(bump, "class", &class)),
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

fn is_external(href: &str) -> bool {
    href.starts_with("http:") || href.starts_with("https:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_classes() {
        for (href, class) in [
            ("/blog/", "link-blog"),
            ("/blog/hello-again/", "link-blog"),
            ("/updates/", "link-updates"),
            ("/notes/ai/", "link-notes"),
            ("/tags/xr/", "link-tags"),
        ] {
            assert_eq!(destination_class(href).as_deref(), Some(class));
        }
        for href in ["/credits/", "/", "https://example.com/blog/", "#fn-1"] {
            assert_eq!(destination_class(href), None);
        }
    }
}
