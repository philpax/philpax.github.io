//! The highlighter's colours, as part of the stylesheet.

use arborium_theme::{
    HIGHLIGHTS,
    theme::{Color, Style, Theme, builtin},
};

/// The colours of a block of code and of each kind of token in it, from GitHub's light and dark
/// themes.
pub fn css() -> String {
    let (light, dark) = (builtin::github_light(), builtin::github_dark());
    let mut css = format!(
        ".site {{\n  --code-background: {};\n  --code-color: {};\n",
        in_both(light.background, dark.background),
        in_both(light.foreground, dark.foreground),
    );
    let mut tags: Vec<&str> = Vec::new();
    for tag in HIGHLIGHTS.iter().map(|highlight| highlight.tag) {
        if tag.is_empty() || tags.contains(&tag) {
            continue;
        }
        tags.push(tag);
        let (light, dark) = (style(&light, tag), style(&dark, tag));
        let mut declarations = String::new();
        if light.fg.is_some() || dark.fg.is_some() {
            declarations += &format!(" color: {};", in_both(light.fg, dark.fg));
        }
        // These can't depend on the colour scheme, and are the same in the two themes.
        let modifiers = light.modifiers;
        for (is_set, declaration) in [
            (modifiers.underline, " text-decoration: underline;"),
            (modifiers.strikethrough, " text-decoration: line-through;"),
            (modifiers.bold, " font-weight: bold;"),
            (modifiers.italic, " font-style: italic;"),
        ] {
            if is_set {
                declarations += declaration;
            }
        }
        if !declarations.is_empty() {
            css += &format!("  a-{tag} {{{declarations} }}\n");
        }
    }
    css + "}\n"
}

// --- Private implementation details ---

/// A theme's style for the tokens of a tag. Several kinds of token can share one, and a kind
/// that the theme leaves out has the style of its parent.
fn style(theme: &Theme, tag: &str) -> Style {
    let kinds = HIGHLIGHTS.iter().zip(&theme.styles);
    let styled = kinds.clone().filter(|(_, style)| !style.is_empty());
    let of_parent = |tag: &str| {
        let mut parents = styled.clone().filter(|(kind, _)| !kind.tag.is_empty());
        parents.rfind(|(kind, _)| kind.tag == tag)
    };
    kinds
        .filter(|(kind, _)| kind.tag == tag)
        .find_map(|(kind, own)| match own.is_empty() {
            true => of_parent(kind.parent_tag).map(|(_, style)| style),
            false => Some(own),
        })
        .cloned()
        .unwrap_or_default()
}

/// A colour in light and in dark. Where a theme has none, it is that of the text around it.
fn in_both(light: Option<Color>, dark: Option<Color>) -> String {
    let [light, dark] = [light, dark]
        .map(|colour| colour.map_or_else(|| "currentColor".to_string(), |colour| colour.to_hex()));
    format!("light-dark({light}, {dark})")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// Each token's declarations, from a sheet with a rule to a line.
    fn rules(css: &str) -> BTreeMap<&str, Vec<String>> {
        css.lines()
            .filter_map(|line| line.trim().strip_prefix("a-")?.split_once(" { "))
            .map(|(tag, rest)| {
                let declarations = rest.trim_end_matches(" }").split_terminator(';');
                (
                    tag,
                    declarations.map(|one| one.trim().to_string()).collect(),
                )
            })
            .collect()
    }

    /// Compares each side of the `light-dark()`s with the sheet that Arborium writes for that
    /// theme.
    #[test]
    fn each_theme_is_as_arborium_writes_it() {
        let css = css();
        let ours = rules(&css);
        assert!(ours.len() > 20);
        for (theme, side) in [(builtin::github_light(), 0), (builtin::github_dark(), 1)] {
            let of_side = |declaration: &String| {
                let Some((property, colours)) = declaration.split_once("light-dark(") else {
                    return Some(declaration.clone());
                };
                let colour = colours.trim_end_matches(')').split(", ").nth(side).unwrap();
                (colour != "currentColor").then(|| format!("{property}{colour}"))
            };
            let ours: BTreeMap<_, Vec<_>> = (ours.iter())
                .map(|(tag, declarations)| {
                    (*tag, declarations.iter().filter_map(of_side).collect())
                })
                .filter(|(_, declarations): &(_, Vec<_>)| !declarations.is_empty())
                .collect();
            let written = theme.to_css(".site");
            assert_eq!(ours, rules(&written), "{}", theme.name);

            let value = |css: &str, start: &str| {
                let mut lines = css.lines().map(str::trim);
                let value = lines.find_map(|line| line.strip_prefix(start)?.strip_suffix(';'));
                value.unwrap().to_string()
            };
            for property in ["background", "color"] {
                let both = value(&css, &format!("--code-{property}: light-dark("));
                let ours = both.trim_end_matches(')').split(", ").nth(side).unwrap();
                assert_eq!(ours, value(&written, &format!("{property}: ")));
            }
        }
    }
}
