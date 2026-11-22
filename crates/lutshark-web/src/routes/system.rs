// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The *System* view of a Platform Designer file: instances, connections
//! with base addresses, and exports as tables, instead of hundreds of
//! lines of XML.
//!
//! For an evaluator the question behind a system is "which master reaches
//! which slave at which address" (domain separation, `ADV_ARC`), so
//! memory-mapped connections get their own table, sorted by master and
//! base address. The file is read with the same parser as the index
//! (`lutshark-qsys`), at view time; every row links to its line and every
//! name to its identifier page.

use std::fmt::Write as _;

use lutshark_model::RepoPath;
use lutshark_qsys::parse::Attr;
use lutshark_qsys::{Parsed, SystemFile, parse};

use super::browse::{ident_url, path_url};
use crate::html::escape;

/// Line of a byte offset.
struct Lines(Vec<usize>);

impl Lines {
    fn new(text: &str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Self(starts)
    }

    fn line(&self, offset: usize) -> usize {
        self.0.partition_point(|s| *s <= offset).max(1)
    }
}

struct Ctx<'a> {
    project: &'a str,
    version: &'a str,
    path: &'a RepoPath,
    lines: Lines,
}

impl Ctx<'_> {
    fn line_link(&self, offset: usize) -> String {
        let n = self.lines.line(offset);
        format!(
            "<a href=\"{}#L{n}\">{n}</a>",
            escape(&path_url(self.project, self.version, self.path.as_str()))
        )
    }

    fn ident(&self, name: &str) -> String {
        format!(
            "<a href=\"{}\">{}</a>",
            escape(&ident_url(self.project, self.version, name)),
            escape(name)
        )
    }

    /// `inst.iface` with both names linked.
    fn end_point(&self, a: Option<&Attr>) -> String {
        let Some(a) = a else {
            return "<span class=\"muted\">\u{2014}</span>".to_owned();
        };
        match a.value.split_once('.') {
            Some((inst, iface)) => {
                format!("<code>{}.{}</code>", self.ident(inst), self.ident(iface))
            }
            None => format!("<code>{}</code>", escape(&a.value)),
        }
    }

    fn file_link(&self, rel: &str) -> String {
        let dir = self
            .path
            .as_str()
            .rfind('/')
            .map_or("", |i| &self.path.as_str()[..=i]);
        match crate::platform::join(dir, rel) {
            Some(p) => format!(
                "<a href=\"{}\"><code>{}</code></a>",
                escape(&path_url(self.project, self.version, &p)),
                escape(rel)
            ),
            None => format!(
                "<code>{}</code> <span class=\"muted\">(outside the repository)</span>",
                escape(rel)
            ),
        }
    }
}

/// A base address as a number for sorting (`0x8000` before `0x10000`);
/// unparsable values sort after all numbers, by text.
fn address(text: &str) -> (u128, String) {
    let t = text.trim();
    let hex = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X"));
    let n = match hex {
        Some(h) => u128::from_str_radix(&h.replace('_', ""), 16).ok(),
        None => t.parse().ok(),
    };
    n.map_or_else(|| (u128::MAX, t.to_owned()), |n| (n, String::new()))
}

fn table(head: &[&str], rows: &[String], empty: &str) -> String {
    let mut s = String::from("<div class=\"card\"><table class=\"grid\"><thead><tr>");
    for h in head {
        let _ = write!(s, "<th>{h}</th>");
    }
    s.push_str("</tr></thead><tbody>");
    if rows.is_empty() {
        let _ = write!(
            s,
            "<tr><td colspan=\"{}\" class=\"muted\">{empty}</td></tr>",
            head.len()
        );
    }
    for r in rows {
        s.push_str(r);
    }
    s.push_str("</tbody></table></div>");
    s
}

fn system(c: &Ctx<'_>, sys: &SystemFile) -> String {
    let name = lutshark_qsys::system_name(sys, c.path);
    let mm: Vec<_> = sys
        .connections
        .iter()
        .filter(|k| k.base_address.is_some())
        .collect();
    let other: Vec<_> = sys
        .connections
        .iter()
        .filter(|k| k.base_address.is_none())
        .collect();
    let mut s = format!(
        "<p class=\"subtitle\">System {} \u{b7} {} instances \u{b7} {} memory-mapped connections \u{b7} \
         {} other connections \u{b7} {} exports. Read from this file as Platform Designer \
         stores it; links to components are on the identifier pages.</p>",
        c.ident(&name),
        sys.instances.len(),
        mm.len(),
        other.len(),
        sys.exports.len()
    );

    s.push_str(&instances(c, sys));
    s.push_str(&memory_mapped(c, mm));
    s.push_str(&others(c, &other));
    s.push_str(&exports(c, sys));
    s
}

fn instances(c: &Ctx<'_>, sys: &SystemFile) -> String {
    let rows: Vec<String> = sys
        .instances
        .iter()
        .map(|i| {
            format!(
                "<tr><td>{}</td><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                c.ident(&i.name.value),
                i.kind.as_ref().map_or_else(String::new, |k| c.ident(&k.value)),
                escape(i.version.as_deref().unwrap_or("")),
                i.view.as_ref().map_or_else(String::new, |v| c.file_link(&v.value)),
                if i.enabled { "" } else { "<span class=\"badge incomplete\">disabled</span>" },
                c.line_link(i.name.offset),
            )
        })
        .collect();
    format!(
        "<h2 class=\"section\">Instances</h2>{}",
        table(
            &["Instance", "Component", "Version", "Defined by", "", "Line"],
            &rows,
            "No instances."
        )
    )
}

fn memory_mapped(c: &Ctx<'_>, mut mm: Vec<&lutshark_qsys::parse::Connection>) -> String {
    mm.sort_by(|a, b| {
        let key = |k: &lutshark_qsys::parse::Connection| {
            (
                k.start.as_ref().map(|a| a.value.clone()),
                k.base_address.as_deref().map(address),
            )
        };
        key(a).cmp(&key(b))
    });
    let rows: Vec<String> = mm
        .iter()
        .map(|k| {
            format!(
                "<tr><td>{}</td><td>{}</td><td><code>{}</code></td><td>{}</td><td>{}</td></tr>",
                c.end_point(k.start.as_ref()),
                c.end_point(k.end.as_ref()),
                escape(k.base_address.as_deref().unwrap_or("")),
                escape(k.kind.as_deref().unwrap_or("")),
                k.start
                    .as_ref()
                    .map_or_else(String::new, |a| c.line_link(a.offset)),
            )
        })
        .collect();
    format!(
        "<h2 class=\"section\">Memory-mapped connections</h2>\
         <p class=\"muted\">Which master reaches which slave, at which base address.</p>{}",
        table(
            &["Master", "Slave", "Base address", "Kind", "Line"],
            &rows,
            "No memory-mapped connections."
        )
    )
}

fn others(c: &Ctx<'_>, other: &[&lutshark_qsys::parse::Connection]) -> String {
    let rows: Vec<String> = other
        .iter()
        .map(|k| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape(k.kind.as_deref().unwrap_or("")),
                c.end_point(k.start.as_ref()),
                c.end_point(k.end.as_ref()),
                k.start
                    .as_ref()
                    .map_or_else(String::new, |a| c.line_link(a.offset)),
            )
        })
        .collect();
    format!(
        "<h2 class=\"section\">Other connections</h2>{}",
        table(
            &["Kind", "From", "To", "Line"],
            &rows,
            "No other connections."
        )
    )
}

fn exports(c: &Ctx<'_>, sys: &SystemFile) -> String {
    let rows: Vec<String> = sys
        .exports
        .iter()
        .map(|e| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                c.ident(&e.name.value),
                c.end_point(e.internal.as_ref()),
                escape(e.kind.as_deref().unwrap_or("")),
                c.line_link(e.name.offset),
            )
        })
        .collect();
    format!(
        "<h2 class=\"section\">Exports</h2>\
         <p class=\"muted\">Interfaces of instances that leave the system; in the generated HDL \
         their signals are ports named <code>&lt;export&gt;_&lt;signal&gt;</code>.</p>{}",
        table(
            &["Exported as", "Instance interface", "Type", "Line"],
            &rows,
            "No exports."
        )
    )
}

/// The *System* view of a `.qsys` or `.ip` file.
pub(super) fn render(project: &str, version: &str, path: &RepoPath, text: &str) -> String {
    let c = Ctx {
        project,
        version,
        path,
        lines: Lines::new(text),
    };
    match parse(text) {
        Err(e) => format!(
            "<div class=\"alert\" role=\"alert\">Malformed XML at line {}: {}</div>",
            c.lines.line(e.offset),
            escape(&e.message)
        ),
        Ok(Parsed::Other { root }) => format!(
            "<p class=\"muted\">The root element <code>&lt;{}&gt;</code> is neither a Platform \
             Designer system nor an IP-XACT component.</p>",
            escape(&root)
        ),
        Ok(Parsed::System(sys)) => system(&c, &sys),
        Ok(Parsed::Component(ip)) => {
            let name = ip
                .library
                .as_ref()
                .or(ip.name.as_ref())
                .map_or_else(String::new, |n| n.value.clone());
            let rows: Vec<String> = ip
                .interfaces
                .iter()
                .map(|i| {
                    format!(
                        "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
                        c.ident(&i.name.value),
                        escape(i.kind.as_deref().unwrap_or("")),
                        c.line_link(i.name.offset)
                    )
                })
                .collect();
            format!(
                "<p class=\"subtitle\">IP variation {} \u{b7} {} bus interfaces</p>\
                 <h2 class=\"section\">Bus interfaces</h2>{}",
                c.ident(&name),
                ip.interfaces.len(),
                table(
                    &["Interface", "Bus type", "Line"],
                    &rows,
                    "No bus interfaces."
                )
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYS: &str = "<system name=\"$${FILENAME}\">\n\
        <module name=\"cpu\" kind=\"nios\" version=\"1.0\"/>\n\
        <module name=\"ram\" kind=\"onchip\" enabled=\"0\"/>\n\
        <interface name=\"leds\" internal=\"pio.ext\" type=\"conduit\"/>\n\
        <connection kind=\"avalon\" start=\"cpu.data\" end=\"uart.s1\">\n\
        <parameter name=\"baseAddress\" value=\"0x2000\"/></connection>\n\
        <connection kind=\"avalon\" start=\"cpu.data\" end=\"ram.s1\">\n\
        <parameter name=\"baseAddress\" value=\"0x0000\"/></connection>\n\
        <connection kind=\"clock\" start=\"clk.clk\" end=\"cpu.clk\"/>\n\
        </system>\n";

    #[test]
    fn memory_mapped_connections_are_sorted_by_master_and_address() {
        let path = RepoPath::new("hw/soc.qsys").unwrap();
        let html = render("p", "latest", &path, SYS);
        assert!(html.contains("2 instances \u{b7} 2 memory-mapped connections \u{b7} 1 other connections \u{b7} 1 exports"), "{html}");
        let ram = html.find("<code>0x0000</code>").unwrap();
        let uart = html.find("<code>0x2000</code>").unwrap();
        assert!(ram < uart);
        assert!(
            html.contains("href=\"/p/p/latest/source/hw/soc.qsys#L7\">7</a>"),
            "{html}"
        );
        assert!(html.contains("href=\"/p/p/latest/ident/ram\">ram</a>"));
        assert!(html.contains("<span class=\"badge incomplete\">disabled</span>"));
    }

    #[test]
    fn addresses_sort_as_numbers() {
        assert!(address("0x8000") < address("0x10000"));
        assert!(address("4096") < address("0x2000"));
        assert!(address("0x2000") < address("unknown"));
    }

    #[test]
    fn malformed_files_say_where() {
        let path = RepoPath::new("x.qsys").unwrap();
        let html = render("p", "latest", &path, "<system>\n<module>\n");
        assert!(html.contains("Malformed XML at line"), "{html}");
    }
}
