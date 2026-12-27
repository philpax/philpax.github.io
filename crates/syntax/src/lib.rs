//! Highlights code, and gives the stylesheet for that.

use std::sync::{Arc, LazyLock};

use arborium::{Config, GrammarStore, Highlighter, HtmlFormat};
use paxsite_engine::{Cx, query};

pub mod theme;

/// Code in a language that can be highlighted.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Code {
    pub grammar: String,
    pub source: String,
}

/// Inline code as it is written, such as `rs:Option<T>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineCode<'a> {
    /// `None` if it names none that has a grammar.
    pub language: Option<&'a str>,
    /// Without the language.
    pub source: &'a str,
}

/// HTML, or what went wrong.
pub type Highlighted = Result<String, String>;

/// Highlights a piece of code. Most of the time a page takes goes into this, so each piece is
/// done on its own, and only once.
#[query]
pub async fn highlight(_cx: &Cx, code: Code) -> Highlighted {
    highlighter().highlight(&code.grammar, &code.source)
}

/// The highlighter, shared because loading its grammars takes far longer than using them.
pub fn highlighter() -> &'static SyntaxHighlighter {
    static HIGHLIGHTER: LazyLock<SyntaxHighlighter> = LazyLock::new(|| {
        let config = Config {
            html_format: HtmlFormat::CustomElements,
            ..Default::default()
        };
        let highlighter = Highlighter::with_config(config.clone());
        SyntaxHighlighter {
            store: highlighter.store().clone(),
            config,
        }
    });
    &HIGHLIGHTER
}

pub struct SyntaxHighlighter {
    store: Arc<GrammarStore>,
    config: Config,
}

impl SyntaxHighlighter {
    /// The canonical name of a language, or the name as given if it is unknown. `text` for `None`.
    pub fn language_name<'a>(&self, language: Option<&'a str>) -> &'a str {
        match language {
            Some(language) => arborium::detect_language(language).unwrap_or(language),
            None => "text",
        }
    }

    pub fn grammar<'a>(&self, language: Option<&'a str>) -> Option<&'a str> {
        let grammar = match self.language_name(language) {
            "crystal" => "ruby",
            // Fences are commonly tagged `re`; arborium only knows `regex`.
            "re" => "regex",
            name => name,
        };
        self.store.get(grammar).is_some().then_some(grammar)
    }

    /// A colon after anything that has no grammar is part of the code.
    pub fn parse_inline_code<'a>(&self, code: &'a str) -> InlineCode<'a> {
        let split = code.split_once(':').filter(|(language, _)| {
            !language.is_empty()
                && language.chars().all(|c| c.is_ascii_alphabetic())
                && self.grammar(Some(language)).is_some()
        });
        match split {
            Some((language, source)) => InlineCode {
                language: Some(language),
                source,
            },
            None => InlineCode {
                language: None,
                source: code,
            },
        }
    }

    /// Returns HTML. `grammar` must be from [`Self::grammar`].
    pub fn highlight(&self, grammar: &str, code: &str) -> Result<String, String> {
        Highlighter::with_store_and_config(self.store.clone(), self.config.clone())
            .highlight(grammar, code)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{InlineCode, highlighter};

    #[test]
    fn inline_code_language_prefix_requires_a_grammar() {
        let syntax = highlighter();

        for (code, language, source) in [
            ("c:JOIN", Some("c"), "JOIN"),
            ("py:print(1)", Some("py"), "print(1)"),
            ("std::sync::atomic", None, "std::sync::atomic"),
            ("http://example.com", None, "http://example.com"),
            ("store: false", None, "store: false"),
            ("Major: Minor", None, "Major: Minor"),
        ] {
            let expected = InlineCode { language, source };
            assert_eq!(syntax.parse_inline_code(code), expected);
        }
    }

    /// Fence tags the content uses must resolve to a grammar we have compiled in.
    #[test]
    fn fence_language_aliases_resolve_to_a_grammar() {
        let syntax = highlighter();

        assert!(syntax.grammar(Some("re")).is_some());
        assert!(syntax.grammar(Some("regex")).is_some());
        assert!(syntax.grammar(Some("crystal")).is_some());

        // Anything else is prose, not a language.
        assert!(syntax.grammar(Some("std")).is_none());
    }

    /// A grammar that `Cargo.toml` doesn't list is slow in a development build.
    #[test]
    fn every_grammar_is_optimised_in_development() {
        let [manifest, lockfile] = [
            include_str!("../../../Cargo.toml"),
            include_str!("../../../Cargo.lock"),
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
