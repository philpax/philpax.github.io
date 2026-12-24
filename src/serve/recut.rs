//! Decides when the fonts have to be cut again.

use std::collections::BTreeSet;

use crate::fonts::Font;

/// The fonts to serve in place of `current` for pages that ask for `wanted`, or `None` if
/// `current` will do. What counts is the characters that were asked for: a font leaves out those
/// that its original doesn't have, and would never have them all.
///
/// While the site has errors, `wanted` can lack the characters of a page that can't be rendered,
/// so the new ones keep all that `current` have.
pub fn recut(current: &[Font], wanted: &[Font], has_errors: bool) -> Option<Vec<Font>> {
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
    use super::*;
    use crate::artifacts::Source;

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
        assert_eq!(recut(&current, &[font("ab", "1")], false), None);
        let wanted = [font("ad", "1")];
        assert_eq!(recut(&current, &wanted, false).unwrap(), wanted);
        // Whatever sets the others can't be rendered at the moment.
        let kept = [font("abcd", "1")];
        assert_eq!(recut(&current, &wanted, true).unwrap(), kept);
        assert_eq!(recut(&kept, &wanted, false), None);

        let another = [font("a", "2")];
        assert_eq!(recut(&current, &another, false).unwrap(), another);
        assert_eq!(recut(&current, &another, true).unwrap(), [font("abc", "2")]);
        assert_eq!(recut(&[], &wanted, true).unwrap(), wanted);
    }
}
