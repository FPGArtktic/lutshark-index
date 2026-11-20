// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Markdown rendering for README and `.md` files.
//!
//! Markdown in indexed repositories is hostile input. The renderer:
//!
//! * shows raw HTML blocks and inline HTML as text, never as markup, except
//!   HTML comments, which are dropped as on GitHub (the Source view still
//!   shows them);
//! * keeps only `http(s)`, `mailto` and in-page (`#...`) links, and rewrites
//!   relative links to the source browser of the same version; any other
//!   scheme (`javascript:`, `data:`, `file:` ...) drops the link and keeps
//!   its text;
//! * never loads images: an image becomes a link to its file (relative) or
//!   to its URL (absolute), so that viewing a README makes no request to a
//!   third party and the CSP can stay `default-src 'none'`.

use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd, html};

/// How relative links are resolved.
pub struct Links<'a> {
    /// Directory of the Markdown file, relative to the repository root
    /// (empty for the root).
    pub dir: &'a str,
    /// Maps a repository path to its URL in the source browser.
    pub to_url: &'a dyn Fn(&str) -> String,
}

/// Resolves `target` against the file's directory. Returns `None` for
/// targets that would leave the repository.
fn resolve(dir: &str, target: &str) -> Option<String> {
    let (path, fragment) = match target.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (target, None),
    };
    let path = path.split('?').next().unwrap_or("");
    let mut parts: Vec<&str> = if path.starts_with('/') {
        Vec::new()
    } else {
        dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    let joined = parts.join("/");
    Some(match fragment {
        Some(f) if !f.is_empty() => format!("{joined}#{f}"),
        _ => joined,
    })
}

fn safe_url(dest: &str, links: &Links<'_>) -> Option<String> {
    let lower = dest.trim().to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        return Some(dest.trim().to_owned());
    }
    if lower.starts_with('#') {
        return Some(dest.trim().to_owned());
    }
    // Any other scheme ("javascript:", "data:", "vbscript:", "file:" ...).
    let has_scheme = lower.split_once(':').is_some_and(|(s, _)| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    });
    if has_scheme || lower.starts_with("//") {
        return None;
    }
    let resolved = resolve(links.dir, dest.trim())?;
    let (path, frag) = match resolved.split_once('#') {
        Some((p, f)) => (p.to_owned(), format!("#{f}")),
        None => (resolved, String::new()),
    };
    Some(format!("{}{frag}", (links.to_url)(&path)))
}

/// Removes HTML comments from a piece of raw HTML. `open` carries an
/// unterminated comment over to the next piece (pulldown-cmark reports an
/// HTML block line by line).
fn strip_comments(mut html: &str, open: &mut bool) -> String {
    let mut out = String::new();
    loop {
        if *open {
            let Some(end) = html.find("-->") else {
                return out;
            };
            html = &html[end + 3..];
            *open = false;
        } else {
            let Some(start) = html.find("<!--") else {
                out.push_str(html);
                return out;
            };
            out.push_str(&html[..start]);
            html = &html[start + 4..];
            *open = true;
        }
    }
}

/// Renders Markdown to safe HTML.
#[must_use]
pub fn render(source: &str, links: &Links<'_>) -> String {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_GFM;
    let mut dropped_links = 0usize;
    let mut in_image = false;
    let mut in_comment = false;
    let events = Parser::new_ext(source, opts).filter_map(|ev| match ev {
        // Raw HTML is shown as text; comments are dropped.
        Event::Html(h) | Event::InlineHtml(h) => {
            let text = strip_comments(&h, &mut in_comment);
            if text.trim().is_empty() {
                None
            } else {
                Some(Event::Text(CowStr::from(text)))
            }
        }
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => {
            if let Some(u) = safe_url(&dest_url, links) {
                Some(Event::Start(Tag::Link {
                    link_type,
                    dest_url: CowStr::from(u),
                    title,
                    id,
                }))
            } else {
                dropped_links += 1;
                None
            }
        }
        Event::End(TagEnd::Link) if dropped_links > 0 => {
            dropped_links -= 1;
            None
        }
        // Images become links; their alt text is the link text.
        Event::Start(Tag::Image {
            dest_url,
            title,
            id,
            ..
        }) => {
            in_image = true;
            if let Some(u) = safe_url(&dest_url, links) {
                Some(Event::Start(Tag::Link {
                    link_type: LinkType::Inline,
                    dest_url: CowStr::from(u),
                    title,
                    id,
                }))
            } else {
                dropped_links += 1;
                None
            }
        }
        Event::End(TagEnd::Image) if in_image => {
            in_image = false;
            if dropped_links > 0 {
                dropped_links -= 1;
                None
            } else {
                Some(Event::End(TagEnd::Link))
            }
        }
        other => Some(other),
    });
    let mut out = String::with_capacity(source.len() * 3 / 2);
    html::push_html(&mut out, events);
    // External links open without referrer or opener access.
    out.replace(
        "<a href=\"http",
        "<a rel=\"noopener noreferrer nofollow\" href=\"http",
    )
}

/// Whether `name` is a Markdown file.
#[must_use]
pub fn is_markdown(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// The README to show for a directory, if any (README.md preferred).
#[must_use]
pub fn readme<'a>(names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut best: Option<&str> = None;
    for n in names {
        let lower = n.to_ascii_lowercase();
        if lower == "readme.md" {
            return Some(n);
        }
        if best.is_none() && lower.starts_with("readme") && is_markdown(n) {
            best = Some(n);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(src: &str) -> String {
        let f = |p: &str| format!("/p/x/latest/source/{p}");
        render(
            src,
            &Links {
                dir: "docs",
                to_url: &f,
            },
        )
    }

    #[test]
    fn renders_common_markdown() {
        let h = r("# Title\n\n*a* `b`\n\n| x |\n|---|\n| 1 |\n\n- [x] done\n");
        assert!(h.contains("<h1>Title</h1>"));
        assert!(h.contains("<em>a</em>"));
        assert!(h.contains("<code>b</code>"));
        assert!(h.contains("<table>"));
        assert!(h.contains("checkbox"));
    }

    #[test]
    fn github_alerts_are_styled_blockquotes() {
        let h = r("> [!TIP]\n> Use the sandbox.\n");
        assert!(h.contains("markdown-alert-tip"), "{h}");
    }

    #[test]
    fn raw_html_is_text() {
        let h = r("<script>alert(1)</script>\n\nhi <img src=x onerror=alert(1)>\n");
        assert!(!h.contains("<script"));
        assert!(!h.contains("<img"));
        assert!(h.contains("&lt;script&gt;"));
    }

    #[test]
    fn html_comments_are_dropped_but_other_html_stays_text() {
        let h = r(
            "<!-- SPDX-License-Identifier: X -->\n<!--\nmulti\nline -->\n\n# T\n\na <!-- c --> <b>x</b>\n",
        );
        assert!(!h.contains("SPDX"), "{h}");
        assert!(!h.contains("multi"), "{h}");
        assert!(!h.contains("&lt;!--"), "{h}");
        assert!(h.contains("&lt;b&gt;x&lt;/b&gt;"), "{h}");
    }

    #[test]
    fn dangerous_links_are_dropped_and_relative_ones_rewritten() {
        let h = r(
            "[a](javascript:alert(1)) [b](data:text/html,x) [c](../rtl/top.v#L3) [d](https://example.org) [e](#sec)",
        );
        assert!(!h.contains("javascript"));
        assert!(!h.contains("data:"));
        assert!(h.contains(">a<") || h.contains("a "), "{h}");
        assert!(h.contains("href=\"/p/x/latest/source/rtl/top.v#L3\""));
        assert!(h.contains("rel=\"noopener noreferrer nofollow\" href=\"https://example.org\""));
        assert!(h.contains("href=\"#sec\""));
    }

    #[test]
    fn images_become_links_and_are_never_loaded() {
        let h = r("![diagram](img/arch.png) ![remote](https://evil.example/t.gif)");
        assert!(!h.contains("<img"));
        assert!(h.contains("href=\"/p/x/latest/source/docs/img/arch.png\""));
        assert!(h.contains(">diagram</a>"));
    }

    #[test]
    fn links_cannot_leave_the_repository() {
        assert_eq!(resolve("a", "../../etc/passwd"), None);
        assert_eq!(resolve("a/b", "../c.md").as_deref(), Some("a/c.md"));
        assert_eq!(resolve("a", "/top.v").as_deref(), Some("top.v"));
    }

    #[test]
    fn finds_readme() {
        assert_eq!(readme(["a.v", "README.md"].into_iter()), Some("README.md"));
        assert_eq!(
            readme(["readme.markdown"].into_iter()),
            Some("readme.markdown")
        );
        assert_eq!(readme(["notes.md"].into_iter()), None);
    }
}
