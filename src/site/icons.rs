//! The site's icon, in each size that is served.

use paxsite_engine::{Cx, files::sources, query};
use paxsite_images::icon::{self, Icon};

use super::{
    outputs::{File, Output},
    route::Asset,
};

/// The site's icon in each size.
#[query]
pub async fn icons(cx: &Cx) -> Vec<File> {
    let source = sources(cx, [icon::SOURCE.into()]).await.remove(0);
    let file = |asset: Asset, icon: Icon| {
        let source = Some(&*source.path);
        File::new(asset.output(), Output::made(icon), source)
    };
    vec![
        file(Asset::Icon, Icon::large(source.clone())),
        file(Asset::Favicon, Icon::favicon(source.clone())),
    ]
}
