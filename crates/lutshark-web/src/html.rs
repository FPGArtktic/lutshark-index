// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! HTML rendering.
//!
//! The UI is server-rendered and works without JavaScript, so the
//! Content-Security-Policy can forbid scripts entirely. The stylesheet is
//! served from `/static/style.css`; inline SVG icons are part of the markup.
//!
//! Every value that is not a literal in this file goes through [`escape`].
//! Source code and names from indexed repositories are text, never HTML.

use std::fmt::Write as _;

use axum::http::{HeaderMap, header};
use lutshark_auth::{Permission, Principal};

use crate::About;

/// The stylesheet served at `/static/style.css`.
pub const STYLESHEET: &str = include_str!("../static/style.css");

/// Short content hash of [`STYLESHEET`], used in its URL so that browsers
/// fetch a changed stylesheet immediately while caching it otherwise.
#[must_use]
pub fn stylesheet_version() -> &'static str {
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VERSION.get_or_init(|| {
        // FNV-1a, 64 bit: not cryptographic, only a cache key.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in STYLESHEET.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        format!("{h:016x}")
    })
}

/// Name of the theme preference cookie.
pub const THEME_COOKIE: &str = "lutshark_theme";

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

/// Colour theme chosen by the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Theme {
    /// Follow the operating system (`prefers-color-scheme`).
    #[default]
    Auto,
    /// Day theme.
    Light,
    /// Night theme.
    Dark,
}

impl Theme {
    /// Parses a cookie or form value; anything unknown is [`Theme::Auto`].
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::Auto,
        }
    }

    /// Cookie value.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// Reads the theme cookie of a request.
    #[must_use]
    pub fn from_headers(headers: &HeaderMap) -> Self {
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|kv| kv.trim().split_once('='))
            .find(|(k, _)| *k == THEME_COOKIE)
            .map_or(Self::Auto, |(_, v)| Self::parse(v))
    }
}

/// Sidebar entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    /// Project list and source browser (`/projects`, `/p/...`).
    Projects,
    /// Symbol search (`/`).
    Search,
    /// Coverage report (`/coverage`).
    Coverage,
    /// Criteria catalogues of findings (`/criteria`).
    Criteria,
    /// Build and licence information (`/about`).
    About,
    /// No sidebar (login page).
    None,
}

/// Everything around the page content.
#[derive(Debug, Clone, Copy)]
pub struct Chrome<'a> {
    /// Who is looking; `None` hides the user box and the navigation.
    pub principal: Option<&'a Principal>,
    /// Selected theme.
    pub theme: Theme,
    /// Build facts for the footer.
    pub about: &'a About,
    /// Active sidebar entry.
    pub nav: Nav,
    /// Path of this page, used to return here after a theme change.
    pub path: &'a str,
    /// Current search text, shown in the top bar.
    pub query: &'a str,
    /// Project and version the search bar searches; `None` derives them
    /// from `path` on project pages (`/p/<project>/<version>/...`) and
    /// searches every project elsewhere.
    pub scope: Option<(&'a str, &'a str)>,
}

/// Decodes `%XX` escapes of a URL path segment (invalid ones are kept).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Project and version of a project page path (`/p/<project>/<version>/source/...`
/// or `.../ident/...`).
fn scope_of(path: &str) -> Option<(String, String)> {
    let path = path.split(['?', '#']).next()?;
    let mut parts = path.strip_prefix("/p/")?.split('/');
    let project = parts.next().filter(|p| !p.is_empty())?;
    let version = parts.next().filter(|v| !v.is_empty())?;
    matches!(parts.next(), Some("source" | "ident"))
        .then(|| (percent_decode(project), percent_decode(version)))
}

/// Small hand-drawn icons (24x24, stroke based).
pub mod icon {
    /// Magnifier.
    pub const SEARCH: &str = "<circle cx=\"11\" cy=\"11\" r=\"7\"/><path d=\"M20 20l-4-4\"/>";
    /// Bar chart.
    pub const COVERAGE: &str = "<path d=\"M4 20V10M10 20V4M16 20v-7M22 20H2\"/>";
    /// Circled "i".
    pub const ABOUT: &str = "<circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 11v6M12 7.5v.5\"/>";
    /// Sun.
    pub const SUN: &str = "<circle cx=\"12\" cy=\"12\" r=\"4\"/><path d=\"M12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4\"/>";
    /// Crescent moon.
    pub const MOON: &str = "<path d=\"M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z\"/>";
    /// Chip outline, the logo.
    pub const CHIP: &str = "<rect x=\"6\" y=\"6\" width=\"12\" height=\"12\" rx=\"1.5\"/><path d=\"M9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4\"/>";
    /// Port / pin.
    pub const PORT: &str = "<path d=\"M3 12h10\"/><circle cx=\"16\" cy=\"12\" r=\"3\"/>";
    /// Module box.
    pub const MODULE: &str =
        "<rect x=\"4\" y=\"5\" width=\"16\" height=\"14\" rx=\"1.5\"/><path d=\"M4 9h16\"/>";
    /// Wire.
    pub const NET: &str = "<path d=\"M2 16h6l3-8h6l3 8h2\"/>";
    /// Generic symbol.
    pub const SYMBOL: &str = "<path d=\"M8 4L4 12l4 8M16 4l4 8-4 8\"/>";
    /// Folder.
    pub const FOLDER: &str = "<path d=\"M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2h8.5A1.5 1.5 0 0 1 21 8.5v9A1.5 1.5 0 0 1 19.5 19h-15A1.5 1.5 0 0 1 3 17.5z\"/>";
    /// Document.
    pub const FILE: &str = "<path d=\"M6 3h8l4 4v14H6z\"/><path d=\"M14 3v4h4\"/>";
    /// Git branch / tag.
    pub const TAG: &str =
        "<path d=\"M3 12V4h8l10 10-8 8z\"/><circle cx=\"7.5\" cy=\"8.5\" r=\"1.2\"/>";
    /// Git branch.
    pub const BRANCH: &str = "<circle cx=\"6\" cy=\"5\" r=\"2\"/><circle cx=\"6\" cy=\"19\" r=\"2\"/><circle cx=\"18\" cy=\"7\" r=\"2\"/><path d=\"M6 7v10M18 9c0 5-6 4-11 8\"/>";
    /// Git commit.
    pub const COMMIT: &str =
        "<circle cx=\"12\" cy=\"12\" r=\"3.5\"/><path d=\"M2 12h6.5M15.5 12H22\"/>";
    /// Check mark.
    pub const CHECK: &str = "<path d=\"M5 12.5l4.5 4.5L19 7.5\"/>";
    /// Remote / cloud.
    pub const REMOTE: &str =
        "<path d=\"M7 18h10a4 4 0 0 0 .5-7.97A6 6 0 0 0 6.1 9.2 4.5 4.5 0 0 0 7 18z\"/>";
    /// Log out arrow.
    pub const LOGOUT: &str = "<path d=\"M15 4h4v16h-4M10 8l-4 4 4 4M6 12h10\"/>";
}

/// Renders an icon.
#[must_use]
pub fn svg(paths: &str) -> String {
    format!(
        "<svg class=\"ico\" viewBox=\"0 0 24 24\" aria-hidden=\"true\" fill=\"none\" \
         stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\" \
         stroke-linejoin=\"round\">{paths}</svg>"
    )
}

fn theme_toggle(chrome: &Chrome<'_>) -> String {
    // Two buttons; CSS shows the one that switches away from the theme in
    // effect (which in auto mode only the browser knows).
    format!(
        "<form method=\"post\" action=\"/theme\" class=\"theme-toggle\">\
         <input type=\"hidden\" name=\"back\" value=\"{back}\">\
         <button class=\"icon-btn to-dark\" name=\"theme\" value=\"dark\" title=\"Night theme\">{moon}</button>\
         <button class=\"icon-btn to-light\" name=\"theme\" value=\"light\" title=\"Day theme\">{sun}</button>\
         </form>",
        back = escape(chrome.path),
        moon = svg(icon::MOON),
        sun = svg(icon::SUN),
    )
}

fn top_bar(chrome: &Chrome<'_>) -> String {
    let mut search = String::new();
    if chrome.principal.is_some_and(|p| p.can(Permission::Search)) {
        let scope = chrome
            .scope
            .map(|(p, v)| (p.to_owned(), v.to_owned()))
            .or_else(|| scope_of(chrome.path));
        let (hidden, placeholder) = match &scope {
            Some((p, v)) => (
                format!(
                    "<input type=\"hidden\" name=\"project\" value=\"{}\">\
                     <input type=\"hidden\" name=\"version\" value=\"{}\">",
                    escape(p),
                    escape(v)
                ),
                format!("Search {p} {v}: declarations, pins, files\u{2026}"),
            ),
            None => (
                String::new(),
                "Search declarations: ports, nets, modules, entities, clocks, pins, files\u{2026}"
                    .to_owned(),
            ),
        };
        let _ = write!(
            search,
            "<form class=\"search\" method=\"get\" action=\"/\" role=\"search\">{icon}{hidden}\
             <input name=\"q\" value=\"{q}\" placeholder=\"{ph}\" \
             aria-label=\"Search symbols\" autocomplete=\"off\"></form>",
            icon = svg(icon::SEARCH),
            q = escape(chrome.query),
            ph = escape(&placeholder),
        );
    }
    let mut user = String::new();
    if let Some(p) = chrome.principal {
        let name = p.user.as_deref().unwrap_or("anonymous");
        let initial = name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        let _ = write!(
            user,
            "<div class=\"user\"><span class=\"avatar\">{}</span>\
             <span class=\"who\"><span>{}</span><small>{}</small></span>",
            escape(&initial),
            escape(name),
            escape(p.role.as_str()),
        );
        if p.user.is_some() {
            let _ = write!(
                user,
                "<form method=\"post\" action=\"/logout\"><button class=\"icon-btn\" \
                 title=\"Log out\">{}</button></form>",
                svg(icon::LOGOUT)
            );
        }
        user.push_str("</div>");
    }
    format!(
        "<header class=\"topbar\"><a class=\"brand\" href=\"/\">{chip}<span>lutshark</span></a>\
         {search}<div class=\"spacer\"></div>{toggle}{user}</header>",
        chip = svg(icon::CHIP),
        toggle = theme_toggle(chrome),
    )
}

fn sidebar(chrome: &Chrome<'_>) -> String {
    let Some(p) = chrome.principal else {
        return String::new();
    };
    let mut s = String::from("<nav class=\"sidebar\">");
    let mut item = |nav: Nav, href: &str, ico: &str, label: &str| {
        let active = if chrome.nav == nav {
            " class=\"active\" aria-current=\"page\""
        } else {
            ""
        };
        let _ = write!(
            s,
            "<a href=\"{href}\"{active}>{}<span>{label}</span></a>",
            svg(ico)
        );
    };
    item(Nav::Projects, "/projects", icon::FOLDER, "Projects");
    item(Nav::Search, "/", icon::SEARCH, "Symbols");
    if p.can(Permission::ViewCoverage) {
        item(
            Nav::Coverage,
            "/coverage",
            icon::COVERAGE,
            "Index completeness",
        );
    }
    if p.can(Permission::ViewComments) {
        item(Nav::Criteria, "/criteria", icon::TAG, "CC catalogues");
    }
    item(Nav::About, "/about", icon::ABOUT, "About");
    s.push_str("</nav>");
    s
}

/// Renders a complete page. `body` must already be escaped HTML.
///
/// The footer with the link to the Corresponding Source (AGPL section 13)
/// is part of every page and must not be removed.
#[must_use]
pub fn page(title: &str, chrome: &Chrome<'_>, body: &str) -> String {
    let theme_attr = match chrome.theme {
        Theme::Auto => String::new(),
        t => format!(" data-theme=\"{}\"", t.as_str()),
    };
    let layout = if chrome.nav == Nav::None {
        "layout bare"
    } else {
        "layout"
    };
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\"{theme_attr}><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"color-scheme\" content=\"light dark\">\
         <title>{title} · lutshark-index</title>\
         <link rel=\"stylesheet\" href=\"/static/style.css?v={rev}\"></head>\
         <body>{top}<div class=\"{layout}\">{side}<main>{body}{footer}</main></div></body></html>\n",
        title = escape(title),
        top = top_bar(chrome),
        side = sidebar(chrome),
        footer = footer(chrome.about),
        // Cache busting: the URL changes whenever the stylesheet does.
        rev = stylesheet_version(),
    )
}

/// The AGPL section 13 footer.
#[must_use]
pub fn footer(about: &About) -> String {
    format!(
        "<footer>lutshark-index {version} &middot; \
         <a href=\"{link}\" rel=\"noopener\">Source code</a> of this tool build \
         (commit <code>{commit}</code>) &middot; licensed under the \
         GNU Affero General Public License v3.0 only</footer>",
        version = escape(&about.version),
        link = escape(&about.source_link),
        commit = escape(&about.commit),
    )
}

/// Whether `back` is a safe local path to redirect to after a theme
/// change (no scheme, no `//host`, no backslash or control characters).
#[must_use]
pub fn is_local_path(back: &str) -> bool {
    back.starts_with('/')
        && !back.starts_with("//")
        && back.len() <= 2048
        && !back.chars().any(|c| c == '\\' || c.is_control())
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

    #[test]
    fn theme_values() {
        assert_eq!(Theme::parse("dark"), Theme::Dark);
        assert_eq!(Theme::parse("light"), Theme::Light);
        assert_eq!(Theme::parse("<x>"), Theme::Auto);
    }

    #[test]
    fn project_pages_scope_the_search() {
        assert_eq!(
            scope_of("/p/demo/release%2F1.0/source/rtl/top.v?mark=x"),
            Some(("demo".to_owned(), "release/1.0".to_owned()))
        );
        assert_eq!(
            scope_of("/p/demo/latest/ident/clk"),
            Some(("demo".to_owned(), "latest".to_owned()))
        );
        assert_eq!(scope_of("/p/demo/comments"), None);
        assert_eq!(scope_of("/coverage"), None);
    }

    #[test]
    fn only_local_paths_are_redirect_targets() {
        for ok in ["/", "/coverage", "/?q=clk"] {
            assert!(is_local_path(ok), "{ok}");
        }
        for bad in [
            "",
            "//evil.example",
            "https://evil.example",
            "/\\evil",
            "/\nx",
            "x",
        ] {
            assert!(!is_local_path(bad), "{bad:?}");
        }
    }
}
