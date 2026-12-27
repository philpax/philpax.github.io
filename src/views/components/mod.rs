//! The components of the site. A component that Markdown can use is one file and one entry in the
//! list at the end of this one.

mod bluesky_post;
mod city_poster;
mod code;
mod date;
mod document_meta;
mod footnote;
mod heading;
mod link;
mod month_day_date;
mod month_day_date_range;
mod music_library;
mod notes_index;
mod pr_meta;
mod pr_timeline;
mod tag;

use futures_util::{FutureExt as _, future::BoxFuture};
use paxhtml::Element;
use paxsite_content::tree::Node;
use serde::de::DeserializeOwned;

use super::tree::{Loading, Rendering};

pub use bluesky_post::BlueskyPost;
pub use code::*;
pub use date::*;
pub use document_meta::*;
pub use footnote::*;
pub use heading::*;
pub use link::*;
pub use notes_index::*;
pub use tag::*;

/// A component that Markdown can use, by the name of its type. The fields are the attributes of its
/// tag. A field that is a `bool` is an attribute without a value, and needs `#[serde(default)]`.
pub trait Component: DeserializeOwned + Send + Sync + 'static {
    type Loaded: Send + Sync + 'static;

    /// Whether it stands between paragraphs, and can't be in a line.
    const IS_BLOCK: bool;
    /// Whether it holds the text between its tag and its closing tag. Otherwise it has none.
    const HOLDS_TEXT: bool = false;

    /// How many of the last nodes `before` its tag belong to it. They are drawn as its children.
    fn count_before(_before: &[Node]) -> usize {
        0
    }

    /// Loads all that is needed to draw it. An error is one of the document.
    fn load(&self, loading: &Loading) -> impl Future<Output = Result<Self::Loaded, String>> + Send;

    fn render<'a>(
        &self,
        rendering: Rendering<'a>,
        loaded: &Self::Loaded,
        children: Element<'a>,
    ) -> Element<'a>;
}

/// A [`Component`] of any type, with what it loaded.
pub trait Ready: Send + Sync {
    fn is_block(&self) -> bool;
    fn render<'a>(&self, rendering: Rendering<'a>, children: Element<'a>) -> Element<'a>;
}

/// What there is to know of a [`Component`] before it is read from a tag.
#[derive(Clone, Copy)]
pub struct Definition {
    /// The name of its tag.
    pub name: &'static str,
    /// See the constants and functions of [`Component`].
    pub is_block: bool,
    pub holds_text: bool,
    pub count_before: fn(&[Node]) -> usize,
    pub load: Load,
}

/// Reads a component from its tag, and loads what it shows.
pub type Load = for<'a> fn(
    &'a paxsite_content::Component,
    &'a Loading<'a>,
) -> BoxFuture<'a, Result<Box<dyn Ready>, String>>;

/// The component that a tag of this name stands for, if there is one.
pub fn definition(name: &str) -> Option<Definition> {
    let mut all = MARKDOWN.iter();
    all.find(|definition| definition.name == name).copied()
}

/// The style that sets a `.stack`'s gap to a step of the spacing scale, such as `2-5`.
pub fn gap(step: &str) -> String {
    format!("--stack: var(--s-{step})")
}

// --- Private implementation details ---

struct Loaded<C: Component>(C, C::Loaded);

impl<C: Component> Ready for Loaded<C> {
    fn is_block(&self) -> bool {
        C::IS_BLOCK
    }

    fn render<'a>(&self, rendering: Rendering<'a>, children: Element<'a>) -> Element<'a> {
        self.0.render(rendering, &self.1, children)
    }
}

const fn define<C: Component>(name: &'static str) -> Definition {
    Definition {
        name,
        is_block: C::IS_BLOCK,
        holds_text: C::HOLDS_TEXT,
        count_before: C::count_before,
        load: |tag, loading| {
            async move {
                let component: C = tag.read()?;
                let loaded = component.load(loading).await?;
                Ok(Box::new(Loaded(component, loaded)) as Box<dyn Ready>)
            }
            .boxed()
        },
    }
}

macro_rules! markdown {
    ($($module:ident::$name:ident,)*) => {
        &[$(define::<$module::$name>(stringify!($name)),)*]
    };
}

/// Every component that Markdown can use.
const MARKDOWN: &[Definition] = markdown![
    bluesky_post::BlueskyPost,
    city_poster::CityPoster,
    month_day_date::MonthDayDate,
    month_day_date_range::MonthDayDateRange,
    music_library::MusicLibrary,
    pr_meta::PrMeta,
    pr_timeline::PrTimeline,
];
