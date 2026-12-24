//! Finds the characters each face must cover: the pages' text (by the elements the sheet sets
//! in each face) plus what the sheet and script draw.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

use scraper::{ElementRef, Html, Node, Selector};

/// Which of the sheet's faces a font is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// `--f-ui`, the default: everything.
    Ui,
    /// `--f-display`: headings.
    Display,
    /// `--f-body`: prose and the other reading text.
    Body,
    /// `--f-mono`: code.
    Mono,
    /// `--f-wordmark`: the site's name.
    Wordmark,
}

/// Characters each role's face must cover.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Characters(BTreeMap<Role, BTreeSet<char>>);

impl Characters {
    /// Characters one page needs. Pages that don't load the sheet need none.
    pub fn of_page(html: &str) -> Self {
        static SELECTORS: LazyLock<[(Role, Selector); 5]> = LazyLock::new(|| {
            Role::ALL.map(|role| {
                let selectors = role.selectors().join(", ");
                let selector = Selector::parse(&selectors).expect("role selectors are valid");
                (role, selector)
            })
        });
        if !html.contains("/styles.css") {
            return Self::default();
        }
        let document = Html::parse_document(html);
        let of_role = |(role, selector): &(Role, Selector)| {
            let mut characters = BTreeSet::new();
            for element in document.select(selector) {
                // Embeds sit in prose but take the chrome's face; their own reading text
                // (a caption, a quote) is matched by the selector itself.
                element_characters(element, *role == Role::Body, &mut characters);
            }
            (*role, characters)
        };
        Self(SELECTORS.iter().map(of_role).collect())
    }

    pub fn merge(&mut self, other: &Characters) {
        for (role, characters) in &other.0 {
            self.0.entry(*role).or_default().extend(characters);
        }
    }

    /// Adds what the sheet and the script put on the page, printable ASCII, and then the other
    /// case of every character. The wordmark only sets the site's name.
    pub fn add_generated(&mut self, sheet: &str, script: &str) {
        let generated: BTreeSet<char> = css_content_strings(sheet)
            .chars()
            .chain(script_characters(script))
            .chain(BROWSER_GENERATED.chars())
            .chain(' '..='~')
            .filter(|c| !c.is_control())
            .collect();
        for role in Role::ALL {
            let characters = self.0.entry(role).or_default();
            if role != Role::Wordmark {
                characters.extend(&generated);
            }
            // The sheet changes case on labels.
            let cased = |c: &char| c.to_lowercase().chain(c.to_uppercase());
            let cased: Vec<char> = characters.iter().flat_map(cased).collect();
            characters.extend(cased);
        }
    }

    /// In order, each once.
    pub fn of_role(&self, role: Role) -> impl Iterator<Item = char> {
        self.0.get(&role).into_iter().flatten().copied()
    }
}

// --- Private implementation details ---

impl Role {
    const ALL: [Self; 5] = [
        Self::Ui,
        Self::Display,
        Self::Body,
        Self::Mono,
        Self::Wordmark,
    ];

    /// The elements that the face sets, by the selectors of the sheet's rules for it; a test
    /// compares the two. The UI face is the default and takes everything; the others take
    /// everything inside their elements, even if a nested rule switches back.
    fn selectors(self) -> &'static [&'static str] {
        match self {
            Self::Ui => &[".site"],
            Self::Display => &[".site h1", ".site h2", ".site h3"],
            Self::Body => &[
                ".prose",
                ".page-head p",
                ".summary > p",
                ".social-card blockquote",
                ".document-header hgroup p",
                ".notes-index-entry > p",
            ],
            Self::Mono => &[".site :where(code, kbd, samp, pre)"],
            Self::Wordmark => &[".site-brand"],
        }
    }
}

/// Attributes rendered as text: `alt`, `placeholder`, `value`, option `label`.
const RENDERED_ATTRIBUTES: &[&str] = &["alt", "placeholder", "value", "label"];

/// Visible text inside `element`, plus its rendered attributes. With
/// `skip_embeds`, leaves out what's inside an `.embed` within it.
fn element_characters(element: ElementRef<'_>, skip_embeds: bool, set: &mut BTreeSet<char>) {
    for node in element.descendants() {
        let in_embed = || {
            std::iter::once(node)
                .chain(node.ancestors())
                .take_while(|ancestor| ancestor.id() != element.id())
                .filter_map(ElementRef::wrap)
                .any(|ancestor| ancestor.value().classes().any(|class| class == "embed"))
        };
        if skip_embeds && in_embed() {
            continue;
        }
        match node.value() {
            Node::Text(text) => {
                let hidden = node
                    .parent()
                    .and_then(|p| p.value().as_element().map(|e| e.name()))
                    .is_some_and(|name| matches!(name, "script" | "style"));
                if !hidden {
                    set.extend(text.chars().filter(|c| !c.is_control()));
                }
            }
            Node::Element(e) => {
                for name in RENDERED_ATTRIBUTES {
                    if let Some(value) = e.attr(name) {
                        set.extend(value.chars().filter(|c| !c.is_control()));
                    }
                }
            }
            _ => {}
        }
    }
}

/// Characters the browser draws itself: `text-overflow` ellipsis, `<q>` quotes,
/// disclosure markers.
const BROWSER_GENERATED: &str = "…“”‘’▸▾";

/// Every `content:` string in the sheet, escapes decoded.
pub fn css_content_strings(sheet: &str) -> String {
    let mut out = String::new();
    for value in sheet.split("content:").skip(1) {
        let mut chars = value.chars();
        // Up to the end of the declaration.
        while let Some(quote) = chars.next().filter(|c| !matches!(c, ';' | '}')) {
            if matches!(quote, '\'' | '"') {
                css_string(&mut chars, quote, &mut out);
            }
        }
    }
    out
}

/// Adds the rest of a string that `quote` ends to `out`.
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

    /// Whether `characters` have each of those in `text` for a face.
    fn has(characters: &Characters, role: Role, text: &str) -> bool {
        let of_role: BTreeSet<char> = characters.of_role(role).collect();
        text.chars().all(|c| of_role.contains(&c))
    }

    /// Each selector of the rules in `sheet` that use the value of `token`.
    fn selectors_using(sheet: &str, token: &str) -> BTreeSet<String> {
        let mut selectors = BTreeSet::new();
        for (at, _) in sheet.match_indices(&format!("var({token})")) {
            // Out of the declaration, past any rule before it in the same one.
            let mut depth = 0;
            let open = sheet[..at].rfind(|c| {
                match c {
                    '}' => depth += 1,
                    '{' if depth == 0 => return true,
                    '{' => depth -= 1,
                    _ => {}
                }
                false
            });
            let before = &sheet[..open.unwrap()];
            let rule = before.rsplit(['{', '}', ';']).next().unwrap();
            let mut depth = 0;
            let list = rule.split(|c| {
                match c {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                c == ',' && depth == 0
            });
            selectors.extend(list.map(|one| one.split_whitespace().collect::<Vec<_>>().join(" ")));
        }
        selectors
    }

    /// Or a font could lack the characters of what a new rule sets in it.
    #[test]
    fn the_selectors_are_those_of_the_sheet() {
        let sheet: String = (crate::styles::site_sources().values())
            .flat_map(|source| source.split("/*"))
            .map(|part| part.split_once("*/").map_or(part, |(_, rest)| rest))
            .collect();
        for (role, token) in [
            (Role::Display, "--f-display"),
            (Role::Body, "--f-body"),
            (Role::Mono, "--f-mono"),
            (Role::Wordmark, "--f-wordmark"),
        ] {
            let ours: BTreeSet<_> = role.selectors().iter().map(|one| one.to_string()).collect();
            assert_eq!(selectors_using(&sheet, token), ours, "{token}");
        }
        assert!(selectors_using(&sheet, "--f-ui").contains(".site"));
    }

    #[test]
    fn page_text_goes_to_the_faces_that_set_it() {
        let html = r#"<html><head><title>Ⓣ</title><link rel="stylesheet" href="/styles.css">
            <script>var s = "Ⓢ";</script></head><body class="site">
            <a class="site-brand" href="/"><img alt="Ⓐ">Philpax</a>
            <h1>Héading</h1>
            <div class="prose"><p>Prōse <code>cødé</code></p></div>
            <input placeholder="Filtér">
            </body></html>"#;
        let c = Characters::of_page(html);
        assert!(has(&c, Role::Wordmark, "PⒶ") && !has(&c, Role::Wordmark, "H"));
        assert!(has(&c, Role::Display, "é") && !has(&c, Role::Display, "ō"));
        assert!(has(&c, Role::Body, "ōø"));
        assert!(has(&c, Role::Mono, "ø") && !has(&c, Role::Mono, "ō"));
        assert!(has(&c, Role::Ui, "éōøPⒶ"));
        assert!(!has(&c, Role::Ui, "Ⓣ") && !has(&c, Role::Ui, "Ⓢ"));
    }

    #[test]
    fn embeds_in_prose_keep_to_the_chrome() {
        let html = r#"<html><head><link rel="stylesheet" href="/styles.css"></head>
            <body class="site"><div class="prose"><p>Prōse</p>
            <figure class="city-poster embed"><span>Ëmbed</span>
            <figcaption><div class="prose"><p>Captiøn</p></div></figcaption></figure>
            </div></body></html>"#;
        let c = Characters::of_page(html);
        assert!(has(&c, Role::Body, "ōø"));
        assert!(!has(&c, Role::Body, "Ë") && has(&c, Role::Ui, "Ë"));
    }

    #[test]
    fn a_folders_index_in_prose_has_reading_text() {
        let html = r#"<html><head><link rel="stylesheet" href="/styles.css"></head>
            <body class="site"><div class="prose"><nav class="notes-index embed"><ul>
            <li class="notes-index-entry"><h3>Nöte</h3><p>Excërpt</p></li>
            </ul></nav></div></body></html>"#;
        let c = Characters::of_page(html);
        assert!(has(&c, Role::Body, "ë") && !has(&c, Role::Body, "ö"));
    }

    #[test]
    fn pages_without_the_sheet_ask_nothing() {
        let html = "<html><body><h1>Redirecting…</h1></body></html>";
        assert_eq!(Characters::of_page(html), Characters::default());
    }

    #[test]
    fn generated_characters_and_cases() {
        let mut c = Characters::default();
        c.0.entry(Role::Ui).or_default().insert('É');
        c.0.entry(Role::Wordmark).or_default().insert('p');
        c.add_generated(
            "x::before { content: '\\2197'; }",
            "el.textContent = '\\u2192';",
        );
        assert!(has(&c, Role::Ui, "é↗→"));
        assert!(has(&c, Role::Body, "~") && has(&c, Role::Mono, "…"));
        assert_eq!(c.of_role(Role::Wordmark).collect::<String>(), "Pp");
    }
}
