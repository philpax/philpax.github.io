//! The site's icon, in each size that is served.

use paxsite_engine::{Cx, files::sources, query};

use super::outputs::{File, Output};
use crate::icon::{self, Icon};

/// The site's icon in each size.
#[query]
pub async fn icons(cx: &Cx) -> Vec<File> {
    let source = sources(cx, [icon::SOURCE.into()]).await.remove(0);
    let icons = Icon::all(&source).into_iter();
    icons
        .map(|(path, icon)| File::new(path, Output::made(icon), Some(&source.path)))
        .collect()
}
