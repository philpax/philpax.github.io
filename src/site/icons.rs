//! The site's icon, in each size that is served.

use paxsite_engine::{Cx, Level, Query};

use super::{
    files::{SOURCES_LEVEL, sources},
    outputs::{Output, Part, Rank},
};
use crate::icon::{self, Icon};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Icons;

impl Query for Icons {
    type Output = Part;
    const LEVEL: Level = Level::above(&[SOURCES_LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let source = sources(&cx, vec![icon::SOURCE.into()]).await.remove(0);
        let mut icons = Part::default();
        for (path, icon) in Icon::all(&source) {
            icons.add(path, Rank::Default, Output::made(icon), Some(&source.path));
        }
        icons
    }
}
