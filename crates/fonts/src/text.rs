//! Finds the characters that each family of fonts must cover: the text of the pages, by the elements
//! that the stylesheet sets in it, and what the stylesheet and the script draw.

use std::collections::{BTreeMap, BTreeSet};

use scraper::{ElementRef, Html, Node};

use crate::{FACES, Families};

/// The characters that each family must cover.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Characters(BTreeMap<String, BTreeSet<char>>);

impl Characters {
    /// The characters of a page with the stylesheet that `families` is of. The family of the whole
    /// page gets all of them, since the script can move text to anywhere.
    pub fn of_page(html: &str, families: &Families) -> Self {
        let document = Html::parse_document(html);
        let mut characters = Self::default();
        for body in document.root_element().child_elements() {
            if body.value().name() != "body" {
                continue;
            }
            let root = Set::of(body, &Set::default(), families);
            let mut text = BTreeSet::new();
            characters.add(body, &root, families, &mut text);
            for family in root.0 {
                characters.0.entry(family).or_default().extend(&text);
            }
        }
        characters
    }

    pub fn merge(&mut self, other: &Characters) {
        for (family, characters) in &other.0 {
            let all = self.0.entry(family.clone()).or_default();
            all.extend(characters);
        }
    }

    /// Adds what the stylesheet and the script put on a page, printable ASCII, and then the other
    /// case of every character. A face that only sets what is on the pages needs none of it but the
    /// last.
    pub fn add_generated(&mut self, sheet: &str, script: &str) {
        let generated: BTreeSet<char> = css_content_strings(sheet)
            .chars()
            .chain(script_characters(script))
            .chain(BROWSER_GENERATED.chars())
            .chain(' '..='~')
            .filter(|c| !c.is_control())
            .collect();
        for face in FACES {
            let characters = self.0.entry(face.family.to_string()).or_default();
            if !face.is_static {
                characters.extend(&generated);
            }
            // The sheet's `text-transform` can draw a character in its other case.
            let cased = |c: &char| c.to_lowercase().chain(c.to_uppercase());
            let cased: Vec<char> = characters.iter().flat_map(cased).collect();
            characters.extend(cased);
        }
    }

    /// In order, each once.
    pub fn of_family(&self, family: &str) -> impl Iterator<Item = char> {
        self.0.get(family).into_iter().flatten().copied()
    }

    /// Adds the text in an element that is set in `own`, and to `all` as well.
    fn add(
        &mut self,
        element: ElementRef<'_>,
        own: &Set,
        families: &Families,
        all: &mut BTreeSet<char>,
    ) {
        let tag = element.value();
        if matches!(tag.name(), "script" | "style") {
            return;
        }
        let mut text = BTreeSet::new();
        for attribute in RENDERED_ATTRIBUTES {
            text.extend(tag.attr(attribute).unwrap_or_default().chars());
        }
        for child in element.children() {
            match child.value() {
                Node::Text(child) => text.extend(child.chars()),
                Node::Element(_) => {
                    if let Some(child) = ElementRef::wrap(child) {
                        self.add(child, &Set::of(child, own, families), families, all);
                    }
                }
                _ => {}
            }
        }
        text.retain(|c| !c.is_control());
        for family in &own.0 {
            self.0.entry(family.clone()).or_default().extend(&text);
        }
        all.extend(text);
    }
}

// --- Private implementation details ---

/// The families that an element can be set in. More than one if that isn't certain.
#[derive(Default, Clone)]
struct Set(BTreeSet<String>);

impl Set {
    /// `inherited` is that of the element's parent.
    fn of(element: ElementRef<'_>, inherited: &Self, families: &Families) -> Self {
        let (conditional, certain): (Vec<_>, Vec<_>) = families
            .matching(element)
            .partition(|rule| rule.is_conditional);
        let mut set = match certain.is_empty() {
            true => inherited.clone(),
            false => Self::default(),
        };
        let rules = certain.into_iter().chain(conditional);
        set.0.extend(rules.map(|rule| rule.family.clone()));
        set
    }
}

/// Attributes that browsers draw as text.
const RENDERED_ATTRIBUTES: &[&str] = &["alt", "placeholder", "value", "label"];

/// Characters the browser draws itself: `text-overflow` ellipsis, `<q>` quotes,
/// disclosure markers.
const BROWSER_GENERATED: &str = "…“”‘’▸▾";

/// Every `content:` string in the sheet, escapes decoded.
pub fn css_content_strings(sheet: &str) -> String {
    let mut out = String::new();
    for value in sheet.split("content:").skip(1) {
        let mut chars = value.chars();
        while let Some(quote) = chars.next().filter(|c| !matches!(c, ';' | '}')) {
            if matches!(quote, '\'' | '"') {
                css_string(&mut chars, quote, &mut out);
            }
        }
    }
    out
}

/// Adds the rest of a string to `out`, up to the closing `quote`, with escapes decoded.
fn css_string(chars: &mut std::str::Chars<'_>, quote: char, out: &mut String) {
    while let Some(c) = chars.next().filter(|c| *c != quote) {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let hex: String = chars
            .clone()
            .take_while(char::is_ascii_hexdigit)
            .take(6)
            .collect();
        if hex.is_empty() {
            out.extend(chars.next());
            continue;
        }
        chars.nth(hex.len() - 1);
        // One whitespace character ends an escape.
        if chars.clone().next().is_some_and(char::is_whitespace) {
            chars.next();
        }
        out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
    }
}

/// The script's characters, with `\uXXXX`, `\u{X}` and `\xXX` escapes decoded.
fn script_characters(script: &str) -> impl Iterator<Item = char> + '_ {
    let escaped = script.match_indices('\\').filter_map(|(i, _)| {
        let rest = &script[i + 1..];
        let hex = if let Some(braced) = rest.strip_prefix("u{") {
            braced.split('}').next()?
        } else if let Some(u) = rest.strip_prefix('u') {
            u.get(..4)?
        } else {
            rest.strip_prefix('x')?.get(..2)?
        };
        u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
    });
    script.chars().chain(escaped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_strings_are_decoded() {
        let sheet = "a::before { content: '\\2197'; } b::after{content:\" / \"} c { content: ''; }";
        assert_eq!(css_content_strings(sheet), "↗ / ");
        assert_eq!(css_content_strings("x { content: '\\2197 x'; }"), "↗x");
        assert_eq!(css_content_strings("x { content: '\\'a'; }"), "'a");
        assert_eq!(
            css_content_strings("x{content:';}' '→'}y{content:'↗'}"),
            ";}→↗"
        );
    }

    #[test]
    fn script_escapes_are_decoded() {
        let chars: String = script_characters(r"'→' + '\u{1F600}' + '\xe9'")
            .filter(|c| !c.is_ascii())
            .collect();
        assert_eq!(chars, "→😀é");
    }

    const SHEET: &str =
        ":root { --body: 'Body', serif; --ui: 'UI', serif; --display: 'Display', serif;
            --mono: 'Mono', monospace; --wordmark: 'Wordmark', serif; }
        .site, .embed { font-family: var(--ui); } .site-brand { font-family: var(--wordmark); }
        .prose { font-family: var(--body); } h1 { font-family: var(--display); }
        code { font-family: var(--mono); }";

    fn of_page(html: &str) -> Characters {
        Characters::of_page(html, &Families::of(SHEET).unwrap())
    }

    fn has(characters: &Characters, family: &str, text: &str) -> bool {
        let of_family: BTreeSet<char> = characters.of_family(family).collect();
        text.chars().all(|c| of_family.contains(&c))
    }

    #[test]
    fn page_text_goes_to_the_faces_that_set_it() {
        let html = r#"<html><head><title>Ⓣ</title><script>var s = "Ⓢ";</script></head>
            <body class="site"><a class="site-brand" href="/"><img alt="Ⓐ">Philpax</a>
            <h1>Héading</h1>
            <div class="prose"><p>Prōse <code>cødé</code></p></div>
            <input placeholder="Filtér"><script>"Ⓢ"</script>
            </body></html>"#;
        let c = of_page(html);
        assert!(has(&c, "Wordmark", "PⒶ") && !has(&c, "Wordmark", "H"));
        assert!(has(&c, "Display", "é") && !has(&c, "Display", "ō"));
        assert!(has(&c, "Body", "ō") && !has(&c, "Body", "ø"));
        assert!(has(&c, "Mono", "ø") && !has(&c, "Mono", "ō"));
        assert!(has(&c, "UI", "éōøPⒶ"));
        assert!(!has(&c, "UI", "Ⓣ") && !has(&c, "UI", "Ⓢ"));
    }

    #[test]
    fn a_rule_inside_another_takes_over() {
        let html = r#"<body class="site"><div class="prose"><p>Prōse</p>
            <figure class="embed"><span>Ëmbed</span>
            <figcaption><div class="prose"><p>Captiøn</p></div></figcaption></figure>
            </div></body>"#;
        let c = of_page(html);
        assert!(has(&c, "Body", "ōø") && !has(&c, "Body", "Ë") && has(&c, "UI", "Ë"));
    }

    #[test]
    fn generated_characters_and_cases() {
        let [text, static_text] = [false, true].map(|is_static| {
            let mut faces = FACES.iter();
            faces
                .find(|face| face.is_static == is_static)
                .unwrap()
                .family
        });
        let mut c = Characters::default();
        c.0.entry(text.into()).or_default().insert('É');
        c.0.entry(static_text.into()).or_default().insert('p');
        c.add_generated(
            "x::before { content: '\\2197'; }",
            "el.textContent = '\\u2192';",
        );
        assert!(has(&c, text, "é↗→~…"));
        assert_eq!(c.of_family(static_text).collect::<String>(), "Pp");
    }
}
