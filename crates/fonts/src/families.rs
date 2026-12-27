//! Finds which elements a stylesheet sets in which family of fonts.

use std::collections::BTreeMap;

use lightningcss::{
    properties::{Property, PropertyId, font::FontFamily},
    rules::{CssRule, CssRuleList},
    stylesheet::{ParserOptions, PrinterOptions, StyleSheet},
    traits::ToCss as _,
};
use scraper::{ElementRef, Selector};

/// The rules of a stylesheet that set a family.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Families(Vec<Rule>);

impl Families {
    /// Fails if a rule that sets a family has a selector that can't be matched here, such as one
    /// for a state of an element.
    pub fn of(sheet: &str) -> anyhow::Result<Self> {
        let sheet = StyleSheet::parse(sheet, ParserOptions::default())
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let mut reading = Reading::default();
        reading.add_variables(&sheet.rules);
        reading.add_rules(&sheet.rules, &Context::default())?;
        Ok(Self(reading.rules))
    }

    /// The rules that set the family of an element itself.
    pub(crate) fn matching(&self, element: ElementRef<'_>) -> impl Iterator<Item = &Rule> {
        let rules = self.0.iter();
        rules.filter(move |rule| rule.selector.matches(&element))
    }
}

/// A rule that sets a family.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rule {
    selector: Selector,
    pub family: String,
    /// Whether it depends on something that isn't known here, such as the width of the window.
    pub is_conditional: bool,
}

// --- Private implementation details ---

#[derive(Default)]
struct Reading {
    /// The first family in each variable that has one.
    variables: BTreeMap<String, String>,
    rules: Vec<Rule>,
}

/// The rules that a rule is in.
#[derive(Default, Clone)]
struct Context {
    /// What `&` stands for, or `:scope`.
    parent: Option<String>,
    is_conditional: bool,
}

impl Reading {
    /// The variables of the root, where all families are.
    fn add_variables(&mut self, rules: &CssRuleList) {
        for rule in &rules.0 {
            let CssRule::Style(style) = rule else {
                continue;
            };
            for property in &style.declarations.declarations {
                if let Property::Custom(custom) = property
                    && let Ok(value) = property.value_to_css_string(PrinterOptions::default())
                    && let Some(family) = first_family(&value)
                {
                    self.variables.insert(custom.name.as_ref().into(), family);
                }
            }
        }
    }

    fn add_rules(&mut self, rules: &CssRuleList, context: &Context) -> anyhow::Result<()> {
        let conditional = Context {
            is_conditional: true,
            ..context.clone()
        };
        for rule in &rules.0 {
            match rule {
                CssRule::Style(style) => {
                    let printed = |selector: &lightningcss::selector::Selector| {
                        selector.to_css_string(PrinterOptions::default())
                    };
                    // What the stylesheet itself draws is added to every family.
                    let selectors = style.selectors.0.iter();
                    let selectors = selectors.filter(|selector| !selector.has_pseudo_element());
                    let selectors: Result<Vec<_>, _> = selectors.map(printed).collect();
                    let selectors = selectors.map_err(|error| anyhow::anyhow!("{error}"))?;
                    let selectors = selectors.iter().map(|one| in_parent(one, context));
                    let selectors: Vec<_> = selectors.collect();
                    for property in &style.declarations.declarations {
                        let Some(family) = self.family(property) else {
                            continue;
                        };
                        for selector in &selectors {
                            self.add(selector, &family, context)?;
                        }
                    }
                    let nested = Context {
                        parent: Some(selectors.join(", ")),
                        ..context.clone()
                    };
                    self.add_rules(&style.rules, &nested)?;
                }
                CssRule::LayerBlock(layer) => self.add_rules(&layer.rules, context)?,
                CssRule::Media(media) => self.add_rules(&media.rules, &conditional)?,
                CssRule::Supports(supports) => self.add_rules(&supports.rules, &conditional)?,
                CssRule::Container(container) => self.add_rules(&container.rules, &conditional)?,
                CssRule::Scope(scope) => {
                    let start = scope.scope_start.as_ref();
                    let start = start.map(|start| start.to_css_string(PrinterOptions::default()));
                    let start = start
                        .transpose()
                        .map_err(|error| anyhow::anyhow!("{error}"))?;
                    // Where the scope ends isn't known here.
                    let inside = Context {
                        parent: start.or(context.parent.clone()),
                        is_conditional: true,
                    };
                    self.add_rules(&scope.rules, &inside)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The family that a property sets, if it sets one.
    fn family(&self, property: &Property) -> Option<String> {
        let first = |families: &[FontFamily]| match families.first()? {
            FontFamily::FamilyName(name) => name.to_css_string(PrinterOptions::default()).ok(),
            FontFamily::Generic(_) => None,
        };
        match property {
            Property::FontFamily(families) => first(families),
            Property::Font(font) => first(&font.family),
            // One with a variable.
            Property::Unparsed(unparsed)
                if matches!(
                    unparsed.property_id,
                    PropertyId::FontFamily | PropertyId::Font
                ) =>
            {
                let value = property.value_to_css_string(PrinterOptions::default());
                let value = value.ok()?;
                let (_, rest) = value.split_once("var(")?;
                let name = rest.split([')', ',']).next()?.trim();
                self.variables.get(name).cloned()
            }
            _ => None,
        }
    }

    fn add(&mut self, selector: &str, family: &str, context: &Context) -> anyhow::Result<()> {
        let parsed = Selector::parse(selector);
        let parsed = parsed.map_err(|error| {
            anyhow::anyhow!("`{selector}` can't be the selector of a rule with a font: {error}")
        })?;
        self.rules.push(Rule {
            selector: parsed,
            family: family.to_string(),
            is_conditional: context.is_conditional,
        });
        Ok(())
    }
}

/// The selector of a nested rule, written as one that isn't.
fn in_parent(selector: &str, context: &Context) -> String {
    let Some(parent) = &context.parent else {
        return selector.to_string();
    };
    let parent = format!(":is({parent})");
    match selector.contains('&') || selector.contains(":scope") {
        true => selector.replace('&', &parent).replace(":scope", &parent),
        false => format!("{parent} {selector}"),
    }
}

/// The first of a list of families in a variable. `None` if it has something else.
fn first_family(list: &str) -> Option<String> {
    let first = list.split(',').next()?.trim();
    let name = first.trim_matches(['"', '\'']);
    let is_name = first != name || (name.contains(' ') && !name.contains(['(', '#']));
    let is_listed = list.contains(',') && !name.contains(['(', ')']);
    (is_name || is_listed).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use scraper::Html;

    use super::*;

    const SHEET: &str =
        ":root { --f-body: 'Body Font', serif; --f-ui: \"UI\", sans-serif; --x: red; }
        .site { font-family: var(--f-ui); }
        @layer base { .prose { font-family: var(--f-body); } }
        .prose { & > .note { font-family: var(--f-ui); } .deep { font-family: 'Other'; } }
        @media (width > 1px) { h1 { font-family: var(--f-body); } }
        @scope (.a) to (.b) { :scope i { font-family: var(--f-ui); } }
        b { font-family: inherit; } u::after { font-family: var(--f-ui); }";

    fn families(html: &str) -> Vec<(String, bool)> {
        let families = Families::of(SHEET).unwrap();
        let html = Html::parse_fragment(html);
        let last = html.root_element().descendent_elements().last().unwrap();
        let rules = families.matching(last);
        rules
            .map(|rule| (rule.family.clone(), rule.is_conditional))
            .collect()
    }

    #[test]
    fn a_rule_sets_the_family_that_its_variable_has() {
        for (html, expected) in [
            ("<div class='site'></div>", &[("UI", false)][..]),
            ("<div class='prose'></div>", &[("Body Font", false)]),
            (
                "<div class='prose'><p class='note'></p></div>",
                &[("UI", false)],
            ),
            (
                "<div class='prose'><p><i class='deep'></i></p></div>",
                &[("Other", false)],
            ),
            ("<h1></h1>", &[("Body Font", true)]),
            ("<div class='a'><i></i></div>", &[("UI", true)]),
            ("<b></b>", &[]),
            ("<u></u>", &[]),
        ] {
            let expected = expected.iter();
            let expected: Vec<_> = expected.map(|(name, is)| (name.to_string(), *is)).collect();
            assert_eq!(families(html), expected, "{html}");
        }
    }

    #[test]
    fn a_state_of_an_element_cannot_have_a_font_of_its_own() {
        let error = Families::of("a:hover { font-family: 'A B'; }").unwrap_err();
        assert!(
            error.to_string().starts_with("`a:hover` can't be"),
            "{error}"
        );
    }

    #[test]
    fn the_site_names_every_family_that_is_cut() {
        let sheet: String = paxsite_testing::site_styles().into_values().collect();
        let is_import = |line: &&str| line.starts_with("@import");
        let sheet: Vec<_> = sheet.lines().filter(|line| !is_import(line)).collect();
        let families = Families::of(&sheet.join("\n")).unwrap();
        for face in crate::FACES {
            let mut rules = families.0.iter();
            assert!(
                rules.any(|rule| rule.family == face.family),
                "{}",
                face.name
            );
        }
    }
}
