//! The outputs that take slow work.

use std::path::Path;

use paxsite_engine::{Artifact, Made};

use super::{Server, errors::is_wanted};
use crate::site::Outputs;

impl Server {
    /// Makes the output at `path`. Every open page is told if it fails, or no longer does.
    pub async fn make(&self, path: &Path, artifact: &Artifact) -> anyhow::Result<Made> {
        let engine = self.site.engine();
        let made = engine.make(artifact.clone()).await;
        let is_news = match &made {
            Ok(_) => self.errors.made(path),
            Err(error) => {
                // It is no error if its source has been replaced meanwhile.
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
