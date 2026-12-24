use paxhtml::{Element, bumpalo::Bump, html};

/// A block of `code`, already highlighted, under the name of its language.
pub fn code_block<'a>(bump: &'a Bump, language: &str, code: Element<'a>) -> Element<'a> {
    html! { in bump;
        <pre>
            <span class="code-language">{language}</span>
            <code>{code}</code>
        </pre>
    }
}
