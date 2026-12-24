//! The slow work that a browser has asked for, or will.

use std::path::Path;

use paxsite_engine::{Artifact, Made};

use super::{Server, errors::is_wanted};
use crate::site::Outputs;

impl Server {
    /// Makes what is served at `path`. If that fails, or did before and doesn't any more, everyone
    /// is told.
    pub async fn make(&self, path: &Path, artifact: &Artifact) -> anyhow::Result<Made> {
        let engine = self.site.engine();
        let made = engine.make(artifact.clone()).await;
        let is_news = match &made {
            Ok(_) => self.errors.made(path),
            Err(error) => {
                // Its source can have been replaced meanwhile, and that is no error.
                let outputs = engine.get(Outputs).await.unwrap_or_default();
                is_wanted(&outputs, path, artifact) && self.errors.not_made(path, artifact, error)
            }
        };
        if is_news {
            self.tell_everyone().await;
        }
        made
    }
}
