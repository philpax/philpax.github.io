use std::sync::{Arc, LazyLock};

use arborium::{Config, GrammarStore, Highlighter, HtmlFormat};

pub mod theme;

/// Where a piece of code appears. Only block code reports unknown languages;
/// inline code is usually untagged prose, so a colon in it is not a request.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CodeKind {
    Block,
    Inline,
}

/// The highlighter, shared because loading its grammars takes far longer than using them.
pub fn highlighter() -> &'static SyntaxHighlighter {
    static HIGHLIGHTER: LazyLock<SyntaxHighlighter> = LazyLock::new(Default::default);
    &HIGHLIGHTER
}

pub struct SyntaxHighlighter {
    store: Arc<GrammarStore>,
    config: Config,
}
impl Default for SyntaxHighlighter {
    fn default() -> Self {
        let config = Config {
            html_format: HtmlFormat::CustomElements,
            ..Default::default()
        };
        let highlighter = Highlighter::with_config(config.clone());
        Self {
            store: highlighter.store().clone(),
            config,
        }
    }
}
impl SyntaxHighlighter {
    fn normalize_language(language: Option<&str>) -> &str {
        match language {
            Some(lang) => arborium::detect_language(lang).unwrap_or(lang),
            None => "text",
        }
    }

    fn highlight_language(language: &str) -> &str {
        match language {
            "crystal" => "ruby",
            // Fences are commonly tagged `re`; arborium only knows `regex`.
            "re" => "regex",
            lang => lang,
        }
    }

    /// Display name for a language: canonical name, or `text`.
    pub fn language_name<'a>(&self, language: Option<&'a str>) -> &'a str {
        Self::normalize_language(language)
    }

    /// The grammar that highlights a language, if there is one.
    pub fn grammar<'a>(&self, language: Option<&'a str>) -> Option<&'a str> {
        let grammar = Self::highlight_language(Self::normalize_language(language));
        self.store.get(grammar).is_some().then_some(grammar)
    }

    /// Parse inline code with optional language prefix (e.g., "rs:Option<T>")
    /// Returns (language, code) where language is Some if a valid prefix was found
    pub fn parse_inline_code<'a>(&self, code: &'a str) -> (Option<&'a str>, &'a str) {
        // Look for pattern: alphabetic chars followed by colon
        if let Some(colon_pos) = code.find(':') {
            let potential_lang = &code[..colon_pos];
            // Must be non-empty, alphabetic, and a valid language
            if !potential_lang.is_empty()
                && potential_lang.chars().all(|c| c.is_ascii_alphabetic())
                && self.grammar(Some(potential_lang)).is_some()
            {
                return (Some(potential_lang), &code[colon_pos + 1..]);
            }
        }
        (None, code)
    }

    /// The code's HTML, highlighted by one of the grammars that [`Self::grammar`] gives.
    pub fn highlight(&self, grammar: &str, code: &str) -> Result<String, String> {
        Highlighter::with_store_and_config(self.store.clone(), self.config.clone())
            .highlight(grammar, code)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::SyntaxHighlighter;

    /// A colon only introduces a language when a grammar actually exists for it;
    /// otherwise the text is prose that merely contains a colon.
    #[test]
    fn inline_code_language_prefix_requires_a_grammar() {
        let syntax = SyntaxHighlighter::default();

        assert_eq!(syntax.parse_inline_code("c:JOIN"), (Some("c"), "JOIN"));
        assert_eq!(
            syntax.parse_inline_code("py:print(1)"),
            (Some("py"), "print(1)")
        );

        for code in [
            "std::sync::atomic",
            "http://example.com",
            "store: false",
            "Major: Minor",
        ] {
            assert_eq!(syntax.parse_inline_code(code), (None, code));
        }
    }

    /// Fence tags the content uses must resolve to a grammar we have compiled in.
    #[test]
    fn fence_language_aliases_resolve_to_a_grammar() {
        let syntax = SyntaxHighlighter::default();

        assert!(syntax.grammar(Some("re")).is_some());
        assert!(syntax.grammar(Some("regex")).is_some());
        assert!(syntax.grammar(Some("crystal")).is_some());

        // Anything else is prose, not a language: see `CodeKind::Inline`.
        assert!(syntax.grammar(Some("std")).is_none());
    }

    /// Or a new grammar would be slow in a development build.
    #[test]
    fn every_grammar_is_optimised_in_development() {
        let [manifest, lockfile] = [
            include_str!("../../Cargo.toml"),
            include_str!("../../Cargo.lock"),
        ]
        .map(|file| toml::from_str::<toml::Value>(file).unwrap());
        let optimised = manifest["profile"]["dev"]["package"].as_table().unwrap();
        let packages = lockfile["package"].as_array().unwrap().iter();
        let missing: Vec<_> = packages
            .map(|package| package["name"].as_str().unwrap())
            .filter(|name| name.starts_with("arborium") && !optimised.contains_key(*name))
            .collect();
        assert_eq!(missing, [""; 0]);
    }
}
