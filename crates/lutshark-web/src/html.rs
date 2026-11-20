// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! HTML rendering.
//!
//! Every value that is not a literal in this file goes through [`escape`].
//! Source code and names from indexed repositories are text, never HTML.

use std::fmt::Write as _;

use lutshark_auth::Principal;

use crate::About;

/// Escapes text for use in HTML element content and quoted attributes.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

const STYLE: &str = "body{font-family:sans-serif;max-width:60rem;margin:2rem auto;padding:0 1rem}\
table{border-collapse:collapse}td,th{border:1px solid #ccc;padding:.2rem .5rem;text-align:left}\
footer{margin-top:3rem;font-size:.85rem;color:#555}code{font-family:monospace}";

/// Renders a complete page. `body` must already be escaped HTML.
///
/// The footer with the link to the Corresponding Source (AGPL section 13)
/// is part of every page and must not be removed.
#[must_use]
pub fn page(title: &str, principal: Option<&Principal>, about: &About, body: &str) -> String {
    let mut user = String::new();
    if let Some(p) = principal {
        match &p.user {
            Some(name) => {
                let _ = write!(
                    user,
                    "<p>Signed in as <strong>{}</strong> ({}). \
                     <form method=\"post\" action=\"/logout\" style=\"display:inline\">\
                     <button type=\"submit\">Log out</button></form></p>",
                    escape(name),
                    escape(p.role.as_str()),
                );
            }
            None => {
                let _ = write!(
                    user,
                    "<p>Anonymous access ({}).</p>",
                    escape(p.role.as_str())
                );
            }
        }
    }
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <title>{title} - lutshark-index</title><style>{STYLE}</style></head>\
         <body><header><h1><a href=\"/\">lutshark-index</a></h1>{user}</header>\
         <main><h2>{title}</h2>{body}</main>{footer}</body></html>\n",
        title = escape(title),
        footer = footer(about),
    )
}

/// The AGPL section 13 footer.
#[must_use]
pub fn footer(about: &About) -> String {
    format!(
        "<footer>lutshark-index {version} &middot; \
         <a href=\"{link}\" rel=\"noopener\">Source code</a> of this version \
         (commit <code>{commit}</code>) &middot; licensed under the \
         GNU Affero General Public License v3.0 only</footer>",
        version = escape(&about.version),
        link = escape(&about.source_link),
        commit = escape(&about.commit),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_markup_and_quotes() {
        assert_eq!(
            escape("<script>alert(\"x\")</script>&'"),
            "&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;&amp;&#39;"
        );
    }
}
