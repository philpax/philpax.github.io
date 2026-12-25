//! The site's icon, in each size that is served.

use std::{collections::BTreeMap, path::PathBuf};

use paxsite_engine::{Cx, Level, Query};

use super::files::{SOURCES_LEVEL, sources};
use crate::icon::{self, Icon};

/// By the path of the file from the root of the output.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Icons;

impl Query for Icons {
    type Output = BTreeMap<PathBuf, Icon>;
    const LEVEL: Level = Level::above(&[SOURCES_LEVEL]);

    async fn run(self, cx: Cx<Self>) -> Self::Output {
        let source = sources(&cx, vec![icon::SOURCE.into()]).await.remove(0);
        Icon::all(&source).into()
    }
}
