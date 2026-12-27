//! The site's icon, in each size that is served.

use paxsite_engine::{Cx, query};

use super::{
    files::sources,
    outputs::{Output, Part, Rank},
};
use crate::icon::{self, Icon};

/// The site's icon in each size.
#[query]
pub async fn icons(cx: &Cx) -> Part {
    let source = sources(cx, vec![icon::SOURCE.into()]).await.remove(0);
    let mut icons = Part::default();
    for (path, icon) in Icon::all(&source) {
        icons.add(path, Rank::Default, Output::made(icon), Some(&source.path));
    }
    icons
}
