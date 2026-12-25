//! Which fonts the stylesheet names. That follows from every page, so no query can say it (see
//! [`FontCut`]), and whoever asks for the stylesheet without choosing them gets one without fonts.
//! They are only chosen here: exactly for a build, and for the server so that they seldom change.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

use futures_util::future::join_all;
use paxsite_engine::{Artifact, Engine, Panicked};

use crate::{
    diagnostics::Diagnostic,
    fonts::Font,
    site::{FontCut, Output, Outputs, SiteState, WantedFonts},
};

/// Every output, with fonts for exactly what the pages say, whatever they were before.
pub async fn outputs_with_exact_fonts(
    engine: &Engine,
) -> Result<Arc<BTreeMap<PathBuf, Output>>, Panicked> {
    let fonts = engine.get(WantedFonts).await?;
    engine.edit(|edit| edit.set(FontCut, Vec::clone(&fonts)));
    engine.get(Outputs).await
}

/// Fonts that have been cut and are not in use yet.
pub struct NewFonts(Vec<Font>);

impl NewFonts {
    /// Has the stylesheet name these from now on.
    pub fn put_to_use(self, engine: &Engine) {
        engine.edit(|edit| edit.set(FontCut, self.0));
    }
}

/// Cuts the fonts again if the pages of `site` ask for characters that nobody had asked for, and
/// gives none if those in use will do. This takes seconds. Dropping it doesn't stop the work:
/// whoever needs the same fonts after that finds them made, or waits for the rest.
pub async fn recut(engine: &Engine, site: &SiteState) -> anyhow::Result<Option<NewFonts>> {
    let current = engine.input(&FontCut).unwrap_or_default();
    let has_errors = site.diagnostics.iter().any(Diagnostic::is_error);
    let Some(fonts) = covering(&current, &site.fonts, has_errors) else {
        return Ok(None);
    };
    let made = fonts
        .iter()
        .map(|font| engine.make(Artifact::new(font.clone())));
    for made in join_all(made).await {
        made?;
    }
    Ok(Some(NewFonts(fonts)))
}

// --- Private implementation details ---

/// The fonts to use in place of `current` for pages that ask for `wanted`, or `None` if `current`
/// will do. What counts is the characters that were asked for: a font leaves out those
/// that its original doesn't have, and would never have them all.
///
/// While the site has errors, `wanted` can lack the characters of a page that can't be rendered,
/// so the new ones keep all that `current` have.
fn covering(current: &[Font], wanted: &[Font], has_errors: bool) -> Option<Vec<Font>> {
    let of_face = |wanted: &Font| current.iter().find(|font| font.face == wanted.face);
    let is_covered = |wanted: &Font| {
        of_face(wanted).is_some_and(|font| {
            let has: BTreeSet<char> = font.characters.chars().collect();
            font.source == wanted.source
                && font.axes == wanted.axes
                && wanted.characters.chars().all(|c| has.contains(&c))
        })
    };
    if wanted.iter().all(is_covered) {
        return None;
    }
    let mut fonts = wanted.to_vec();
    if has_errors {
        for font in &mut fonts {
            let before = of_face(font).map_or("", |font| &font.characters);
            let all: BTreeSet<char> = before.chars().chain(font.characters.chars()).collect();
            font.characters = all.into_iter().collect();
        }
    }
    Some(fonts)
}

#[cfg(test)]
mod tests {
    use paxsite_engine::Source;

    use super::*;

    #[test]
    fn fonts_are_cut_again_for_what_was_not_asked_for() {
        let font = |characters: &str, hash: &str| Font {
            face: "figtree".into(),
            source: Source {
                path: "figtree.ttf".into(),
                hash: hash.into(),
            },
            axes: vec![],
            characters: characters.into(),
        };
        let current = [font("abc", "1")];
        assert_eq!(covering(&current, &[font("ab", "1")], false), None);
        let wanted = [font("ad", "1")];
        assert_eq!(covering(&current, &wanted, false).unwrap(), wanted);
        // A page that sets the others may be one that can't be rendered.
        let kept = [font("abcd", "1")];
        assert_eq!(covering(&current, &wanted, true).unwrap(), kept);
        assert_eq!(covering(&kept, &wanted, false), None);

        let another = [font("a", "2")];
        assert_eq!(covering(&current, &another, false).unwrap(), another);
        assert_eq!(
            covering(&current, &another, true).unwrap(),
            [font("abc", "2")]
        );
        assert_eq!(covering(&[], &wanted, true).unwrap(), wanted);
    }
}
