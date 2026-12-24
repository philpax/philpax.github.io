use paxhtml::{DefaultIn, builder::Builder, bumpalo::Bump, html};

pub struct HeadingProps<'bump> {
    /// The heading's level, 1 through 6.
    pub level: u8,
    /// The heading's id, which its anchor links to.
    pub id: String,
    /// A class for the heading, if it needs one.
    pub class: String,
    /// Whether the heading holds a link of its own, which can't sit inside another.
    pub contains_link: bool,
    pub children: Option<paxhtml::Element<'bump>>,
}
impl DefaultIn<'_> for HeadingProps<'_> {
    fn default_in(_bump: &Bump) -> Self {
        Self {
            level: 1,
            id: String::new(),
            class: String::new(),
            contains_link: false,
            children: None,
        }
    }
}

/// A heading with an id, its contents linking to it. One holding a link gets a hanging `#` anchor
/// instead.
#[allow(non_snake_case)]
pub fn Heading<'bump>(bump: &'bump Bump, props: HeadingProps<'bump>) -> paxhtml::Element<'bump> {
    let href = format!("#{}", props.id);
    let contents = match props.contains_link {
        true => html! { in bump;
            <>
                <a class="heading-anchor" href={href}>"# "</a>
                {props.children}
            </>
        },
        false => html! { in bump; <a class="heading-link" href={href}>{props.children}</a> },
    };
    let builder = Builder::new(bump);
    let attrs = [
        Some(builder.attr(("id", props.id))),
        (!props.class.is_empty()).then(|| builder.attr(("class", props.class))),
    ];
    let tag = format!("h{}", props.level.clamp(1, 6));
    builder.tag(&tag, attrs.into_iter().flatten(), false)(contents)
}
