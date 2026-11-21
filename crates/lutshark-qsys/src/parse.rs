// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! Reading Platform Designer files: XML in, plain structs out.
//!
//! Three formats:
//!
//! * `<system>` (`.qsys`, Quartus Standard and Pro up to 23): only the direct
//!   children that carry cross-references are kept: `<module>` (an
//!   instance, with the `logicalView` parameter Quartus Pro writes to name
//!   the `.ip` file that defines it), `<interface>` (an export) and
//!   `<connection>` (with its `baseAddress` parameter, which an auditor
//!   wants next to an Avalon or AXI connection).
//! * IP-XACT `<design>` (`.qsys` of newer Quartus Pro releases, for
//!   example 26.1): the same facts in Altera vendor extensions.
//!   `<altera:module>` is an instance; its name is the `ipxact:library` of
//!   its `<altera:entity_info>` (the name connections use), its type the
//!   `ipxact:name`, and its `logicalView` parameter names the `.ip` file.
//!   `<altera:connection>` (with an `altera:connection_parameter` for the
//!   base address) and `<altera:interface_mapping>` (an export) carry the
//!   same attributes as in `<system>`. The result is a [`SystemFile`], so
//!   nothing downstream depends on the format.
//! * IP-XACT `<component>` (`.ip` files of Quartus Pro, `spirit:` or
//!   `ipxact:` prefix): the VLNV library and name and the names and types
//!   of its bus interfaces. Quartus Pro writes the IP variation name (the
//!   `.ip` file name, also the generated module) as the library; the name
//!   is often the generic component type (`clock_in`).
//!
//! Everything else is read and checked for well-formedness, then dropped.
//! The reader is quick-xml on the in-memory text: no DTD is processed, no
//! entity other than the five predefined ones and character references is
//! decoded, nothing is loaded from anywhere.

use std::fmt;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

/// An attribute value (or element text) and where it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    /// The value after XML attribute-value normalisation.
    pub value: String,
    /// Byte offset of the value (after the opening quote) in the source.
    pub offset: usize,
    /// Whether the value is written literally (no entity or character
    /// reference, no normalised white space), so that byte offsets inside
    /// `value` are also offsets in the source.
    pub literal: bool,
}

impl Attr {
    /// Source offset of byte `at` of the value; the start of the value if
    /// the value is not written literally.
    #[must_use]
    pub fn offset_of(&self, at: usize) -> usize {
        if self.literal && at <= self.value.len() {
            self.offset + at
        } else {
            self.offset
        }
    }
}

/// `<module name=".." kind=".." version=".." enabled="..">`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// Instance name.
    pub name: Attr,
    /// Component type (`kind`): a `_hw.tcl` component, another system or a
    /// Quartus library IP; `altera_generic_component` in Quartus Pro.
    pub kind: Option<Attr>,
    /// Component version, if given.
    pub version: Option<String>,
    /// `false` for `enabled="0"` / `enabled="false"`.
    pub enabled: bool,
    /// The `.ip` file that defines the instance (Quartus Pro
    /// `logicalView` parameter), relative to the system file.
    pub view: Option<Attr>,
}

/// `<interface name=".." internal="inst.iface" type=".." dir="..">`: an
/// interface of an instance exported from the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    /// Name of the exported interface.
    pub name: Attr,
    /// The instance interface it stands for.
    pub internal: Option<Attr>,
    /// Interface type (`clock`, `conduit`, `avalon`, ...).
    pub kind: Option<String>,
}

/// `<connection kind=".." start="inst.iface" end="inst.iface">`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// Connection type (`clock`, `reset`, `avalon`, `axi`, ...).
    pub kind: Option<String>,
    /// Start point (master, source).
    pub start: Option<Attr>,
    /// End point (slave, sink).
    pub end: Option<Attr>,
    /// The `baseAddress` parameter of a memory-mapped connection.
    pub base_address: Option<String>,
}

/// A parsed `<system>` file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemFile {
    /// Byte offset of the `<system` tag.
    pub offset: usize,
    /// The `name` attribute (`$${FILENAME}` in files written by Quartus
    /// Standard).
    pub name: Option<Attr>,
    /// Instances in source order.
    pub instances: Vec<Instance>,
    /// Exported interfaces in source order.
    pub exports: Vec<Export>,
    /// Connections in source order.
    pub connections: Vec<Connection>,
}

/// A bus interface of an IP-XACT component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusInterface {
    /// Interface name.
    pub name: Attr,
    /// Bus type (`clock`, `avalon`, `conduit`, ...).
    pub kind: Option<String>,
}

/// A parsed IP-XACT `<component>` (a Quartus Pro `.ip` file).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IpComponent {
    /// Byte offset of the root tag.
    pub offset: usize,
    /// The VLNV library: the IP variation name in files Quartus Pro
    /// writes (the `.ip` file name, also the generated module).
    pub library: Option<Attr>,
    /// The VLNV name, often the generic component type.
    pub name: Option<Attr>,
    /// Bus interfaces in source order.
    pub interfaces: Vec<BusInterface>,
}

/// What a file turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    /// A Platform Designer system.
    System(SystemFile),
    /// An IP-XACT component.
    Component(IpComponent),
    /// Well-formed up to its root element, which is neither.
    Other {
        /// Name of the root element.
        root: String,
    },
}

/// Malformed XML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlError {
    /// Byte offset at which the reader gave up.
    pub offset: usize,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (byte {})", self.message, self.offset)
    }
}

impl std::error::Error for XmlError {}

/// Byte offset of `part` inside `whole`, if `part` is a slice of it.
fn offset_in(whole: &str, part: &str) -> Option<usize> {
    let off = part.as_ptr().addr().checked_sub(whole.as_ptr().addr())?;
    (off + part.len() <= whole.len()).then_some(off)
}

/// The name without its namespace prefix.
fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

/// Attributes of a start tag, in order, keyed by local name.
fn attributes(e: &BytesStart<'_>, src: &str, tag: usize) -> Result<Vec<(String, Attr)>, String> {
    let mut out = Vec::new();
    for a in e.attributes() {
        let a = a.map_err(|e| e.to_string())?;
        let key = local(a.key.0);
        let raw: &str = &a.value;
        let found = offset_in(src, raw);
        let value = a
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|e| e.to_string())?;
        let literal = found.is_some() && value == raw;
        out.push((
            key.to_owned(),
            Attr {
                value: value.into_owned(),
                offset: found.unwrap_or(tag),
                literal,
            },
        ));
    }
    Ok(out)
}

fn take(attrs: &mut Vec<(String, Attr)>, key: &str) -> Option<Attr> {
    let i = attrs.iter().position(|(k, _)| k == key)?;
    Some(attrs.swap_remove(i).1)
}

/// What is open while reading.
#[derive(Default)]
struct State {
    /// A `<connection>` whose parameters follow.
    connection: Option<Connection>,
    /// Index of an open `<module>`.
    module: Option<usize>,
    /// Inside `<parameter name="logicalView">` of the open module.
    view: bool,
    /// An open IP-XACT `<busInterface>`: its name and bus type so far.
    bus: Option<(Option<Attr>, Option<String>)>,
    /// An open `<altera:module>` of an IP-XACT design, filled from its
    /// children.
    pending: Option<Pending>,
}

/// What is known so far about an `<altera:module>`.
#[derive(Default)]
struct Pending {
    name: Option<Attr>,
    kind: Option<Attr>,
    version: Option<String>,
    enabled: bool,
    view: Option<Attr>,
}

enum Root {
    System(SystemFile),
    /// An IP-XACT design, read into the same structure as a system.
    Design(SystemFile),
    Component(IpComponent),
}

fn is_enabled(attrs: &mut Vec<(String, Attr)>) -> bool {
    take(attrs, "enabled").is_none_or(|v| !matches!(v.value.as_str(), "0" | "false"))
}

/// An element inside an IP-XACT `<design>`, keyed by its parent.
fn design_element(
    sys: &mut SystemFile,
    st: &mut State,
    stack: &[String],
    name: &str,
    mut attrs: Vec<(String, Attr)>,
    empty: bool,
) {
    match (stack.last().map(String::as_str), name) {
        (Some("modules"), "module") if !empty => {
            st.pending = Some(Pending {
                enabled: is_enabled(&mut attrs),
                ..Pending::default()
            });
        }
        (Some("connections"), "connection") => {
            let c = Connection {
                kind: take(&mut attrs, "kind").map(|v| v.value),
                start: take(&mut attrs, "start"),
                end: take(&mut attrs, "end"),
                base_address: None,
            };
            if empty {
                sys.connections.push(c);
            } else {
                st.connection = Some(c);
            }
        }
        (Some("connection"), "connection_parameter") => {
            if let Some(c) = st.connection.as_mut()
                && take(&mut attrs, "parameter_name").is_some_and(|n| n.value == "baseAddress")
            {
                c.base_address = take(&mut attrs, "parameter_value").map(|v| v.value);
            }
        }
        (_, "interface_mapping") => {
            if let Some(n) = take(&mut attrs, "name") {
                sys.exports.push(Export {
                    name: n,
                    internal: take(&mut attrs, "internal"),
                    kind: take(&mut attrs, "type").map(|v| v.value),
                });
            }
        }
        (Some("parameters"), "parameter") if st.pending.is_some() => {
            st.view =
                !empty && take(&mut attrs, "parameterId").is_some_and(|p| p.value == "logicalView");
        }
        _ => {}
    }
}

/// An element inside `<system>`; `depth` is the number of open elements.
fn system_element(
    sys: &mut SystemFile,
    st: &mut State,
    depth: usize,
    name: &str,
    mut attrs: Vec<(String, Attr)>,
    empty: bool,
) {
    match (depth, name) {
        (1, "module") => {
            let Some(n) = take(&mut attrs, "name") else {
                return;
            };
            let enabled = is_enabled(&mut attrs);
            sys.instances.push(Instance {
                name: n,
                kind: take(&mut attrs, "kind"),
                version: take(&mut attrs, "version").map(|v| v.value),
                enabled,
                view: None,
            });
            if !empty {
                st.module = Some(sys.instances.len() - 1);
            }
        }
        (1, "interface") => {
            if let Some(n) = take(&mut attrs, "name") {
                sys.exports.push(Export {
                    name: n,
                    internal: take(&mut attrs, "internal"),
                    kind: take(&mut attrs, "type").map(|v| v.value),
                });
            }
        }
        (1, "connection") => {
            let c = Connection {
                kind: take(&mut attrs, "kind").map(|v| v.value),
                start: take(&mut attrs, "start"),
                end: take(&mut attrs, "end"),
                base_address: None,
            };
            if empty {
                sys.connections.push(c);
            } else {
                st.connection = Some(c);
            }
        }
        (2, "parameter") => {
            let param = take(&mut attrs, "name").map(|n| n.value);
            match (param.as_deref(), st.connection.as_mut(), st.module) {
                (Some("baseAddress"), Some(c), _) => {
                    c.base_address = take(&mut attrs, "value").map(|v| v.value);
                }
                (Some("logicalView"), None, Some(m)) => match take(&mut attrs, "value") {
                    Some(v) => {
                        if let Some(inst) = sys.instances.get_mut(m) {
                            inst.view = Some(v);
                        }
                    }
                    None => st.view = !empty,
                },
                _ => {}
            }
        }
        _ => {}
    }
}

/// An element inside an IP-XACT `<component>`.
fn component_element(
    st: &mut State,
    stack: &[String],
    name: &str,
    mut attrs: Vec<(String, Attr)>,
    empty: bool,
) {
    match (stack, name) {
        ([_, b], "busInterface") if b == "busInterfaces" && !empty => st.bus = Some((None, None)),
        ([_, _, b], "busType") if b == "busInterface" => {
            if let Some(bus) = st.bus.as_mut() {
                bus.1 = take(&mut attrs, "name").map(|v| v.value);
            }
        }
        _ => {}
    }
}

/// Element text: the `logicalView` path, IP-XACT names.
fn text(root: &mut Root, st: &mut State, stack: &[String], raw: &str, src: &str, at: usize) {
    let value = raw.trim();
    if value.is_empty() {
        return;
    }
    let lead = raw.len() - raw.trim_start().len();
    let attr = || Attr {
        value: value.to_owned(),
        offset: offset_in(src, raw).unwrap_or(at) + lead,
        literal: true,
    };
    match root {
        Root::System(sys) => {
            if st.view
                && stack.len() == 3
                && let Some(inst) = st.module.and_then(|m| sys.instances.get_mut(m))
            {
                inst.view = Some(attr());
                st.view = false;
            }
        }
        Root::Design(sys) => match stack {
            [_, n] if n == "name" && sys.name.is_none() => sys.name = Some(attr()),
            [.., m, e, f] if m == "module" && e == "entity_info" => {
                if let Some(p) = st.pending.as_mut() {
                    match f.as_str() {
                        "library" if p.name.is_none() => p.name = Some(attr()),
                        "name" if p.kind.is_none() => p.kind = Some(attr()),
                        "version" if p.version.is_none() => p.version = Some(value.to_owned()),
                        _ => {}
                    }
                }
            }
            [.., p, v] if p == "parameter" && v == "value" && st.view => {
                if let Some(m) = st.pending.as_mut() {
                    m.view = Some(attr());
                }
                st.view = false;
            }
            _ => {}
        },
        Root::Component(ip) => match stack {
            [_, n] if n == "name" && ip.name.is_none() => ip.name = Some(attr()),
            [_, n] if n == "library" && ip.library.is_none() => ip.library = Some(attr()),
            [_, _, b, n] if b == "busInterface" && n == "name" => {
                if let Some(bus) = st.bus.as_mut().filter(|b| b.0.is_none()) {
                    bus.0 = Some(attr());
                }
            }
            _ => {}
        },
    }
}

/// The end of an element; `depth` is the number of elements still open.
fn end(root: &mut Root, st: &mut State, depth: usize, closed: &str) {
    match root {
        Root::System(sys) => match depth {
            1 => {
                if let Some(c) = st.connection.take() {
                    sys.connections.push(c);
                }
                st.module = None;
            }
            2 => st.view = false,
            _ => {}
        },
        Root::Design(sys) => match closed {
            "module" => {
                if let Some(Pending {
                    name: Some(name),
                    kind,
                    version,
                    enabled,
                    view,
                }) = st.pending.take()
                {
                    sys.instances.push(Instance {
                        name,
                        kind,
                        version,
                        enabled,
                        view,
                    });
                }
            }
            "connection" => {
                if let Some(c) = st.connection.take() {
                    sys.connections.push(c);
                }
            }
            "parameter" => st.view = false,
            _ => {}
        },
        Root::Component(ip) => {
            if depth == 2
                && closed == "busInterface"
                && let Some((Some(name), kind)) = st.bus.take()
            {
                ip.interfaces.push(BusInterface { name, kind });
            }
        }
    }
}

/// Parses a Platform Designer file.
///
/// # Errors
///
/// [`XmlError`] if the text is not well-formed XML or has no root element.
pub fn parse(src: &str) -> Result<Parsed, XmlError> {
    let mut reader = Reader::from_str(src);
    let mut stack: Vec<String> = Vec::new();
    let mut root: Option<Root> = None;
    let mut st = State::default();
    loop {
        let at = usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
        let fail = |message: String| XmlError {
            offset: at.min(src.len()),
            message,
        };
        let event = reader.read_event().map_err(|e| fail(e.to_string()))?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let empty = matches!(event, Event::Empty(_));
                let qname = e.name().0;
                let name = local(qname).to_owned();
                let attrs = attributes(e, src, at).map_err(&fail)?;
                match root.as_mut() {
                    None if !stack.is_empty() => {
                        return Err(fail("element outside the root".to_owned()));
                    }
                    None if name == "system" => {
                        let mut attrs = attrs;
                        root = Some(Root::System(SystemFile {
                            offset: at,
                            name: take(&mut attrs, "name"),
                            ..SystemFile::default()
                        }));
                    }
                    None if name == "design" => {
                        root = Some(Root::Design(SystemFile {
                            offset: at,
                            ..SystemFile::default()
                        }));
                    }
                    None if name == "component" => {
                        root = Some(Root::Component(IpComponent {
                            offset: at,
                            ..IpComponent::default()
                        }));
                    }
                    None => {
                        return Ok(Parsed::Other {
                            root: qname.to_owned(),
                        });
                    }
                    Some(_) if stack.is_empty() => {
                        return Err(fail("more than one root element".to_owned()));
                    }
                    Some(Root::System(sys)) => {
                        system_element(sys, &mut st, stack.len(), &name, attrs, empty);
                    }
                    Some(Root::Design(sys)) => {
                        design_element(sys, &mut st, &stack, &name, attrs, empty);
                    }
                    Some(Root::Component(_)) => {
                        component_element(&mut st, &stack, &name, attrs, empty);
                    }
                }
                if !empty {
                    stack.push(name);
                }
            }
            Event::End(_) => {
                let closed = stack.pop().unwrap_or_default();
                if let Some(r) = root.as_mut() {
                    end(r, &mut st, stack.len(), &closed);
                }
            }
            Event::Text(t) => {
                if let Some(r) = root.as_mut() {
                    text(r, &mut st, &stack, t, src, at);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(XmlError {
            offset: src.len(),
            message: "unexpected end of file inside an element".to_owned(),
        });
    }
    match root {
        Some(Root::System(s) | Root::Design(s)) => Ok(Parsed::System(s)),
        Some(Root::Component(c)) => Ok(Parsed::Component(c)),
        None => Err(XmlError {
            offset: src.len(),
            message: "no root element".to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: &str = "<?xml version=\"1.0\"?>\n<!-- c -->\n<system name=\"$${FILENAME}\">\n \
        <module name=\"clk_0\" kind=\"clock_source\" version=\"25.1\" enabled=\"1\">\n  \
        <parameter name=\"clockFrequency\" value=\"50000000\" />\n </module>\n \
        <module name=\"off\" kind=\"x\" enabled=\"0\" />\n \
        <interface name=\"clk\" internal=\"clk_0.clk_in\" type=\"clock\" dir=\"end\" />\n \
        <connection kind=\"avalon\" start=\"m.master\" end=\"s.s0\">\n  \
        <parameter name=\"baseAddress\" value=\"0x1000\" />\n </connection>\n \
        <connection kind=\"clock\" start=\"clk_0.clk\" end=\"m.clk\" />\n</system>\n";

    fn system(src: &str) -> SystemFile {
        match parse(src).unwrap() {
            Parsed::System(s) => s,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reads_instances_exports_and_connections() {
        let s = system(SMALL);
        assert_eq!(s.name.as_ref().unwrap().value, "$${FILENAME}");
        assert_eq!(s.instances.len(), 2);
        let clk = &s.instances[0];
        assert_eq!(clk.name.value, "clk_0");
        assert_eq!(&SMALL[clk.name.offset..clk.name.offset + 5], "clk_0");
        assert_eq!(clk.kind.as_ref().unwrap().value, "clock_source");
        assert_eq!(clk.version.as_deref(), Some("25.1"));
        assert!(clk.enabled);
        assert_eq!(clk.view, None);
        assert!(!s.instances[1].enabled);
        assert_eq!(s.exports[0].name.value, "clk");
        assert_eq!(
            s.exports[0].internal.as_ref().unwrap().value,
            "clk_0.clk_in"
        );
        assert_eq!(s.exports[0].kind.as_deref(), Some("clock"));
        assert_eq!(s.connections.len(), 2);
        assert_eq!(s.connections[0].base_address.as_deref(), Some("0x1000"));
        assert_eq!(s.connections[1].base_address, None);
        let end = s.connections[0].end.as_ref().unwrap();
        assert_eq!(&SMALL[end.offset_of(2)..end.offset_of(4)], "s0");
    }

    #[test]
    fn parameters_of_modules_are_not_base_addresses() {
        let s = system(
            "<system><module name=\"a\" kind=\"k\"><parameter name=\"baseAddress\" value=\"9\"/></module>\
             <connection start=\"a.x\" end=\"b.y\"/></system>",
        );
        assert_eq!(s.connections[0].base_address, None);
    }

    #[test]
    fn quartus_pro_logical_views_name_the_ip_file() {
        let src = "<system name=\"sys\">\n <module name=\"bridge\" kind=\"altera_generic_component\">\n  \
                   <parameter name=\"componentDefinition\"><![CDATA[<x/>]]></parameter>\n  \
                   <parameter name=\"logicalView\">ip/sys/sys_bridge.ip</parameter>\n </module>\n\
                   <module name=\"other\" kind=\"k\"><parameter name=\"logicalView\" value=\"b.ip\"/></module>\n\
                   </system>";
        let s = system(src);
        let v = s.instances[0].view.as_ref().unwrap();
        assert_eq!(v.value, "ip/sys/sys_bridge.ip");
        assert_eq!(&src[v.offset..v.offset + 2], "ip");
        assert_eq!(s.instances[1].view.as_ref().unwrap().value, "b.ip");
    }

    /// The shape of a Quartus Pro 26.1 `.qsys` (IP-XACT design), cut down.
    const DESIGN: &str = "<?xml version=\"1.0\" ?>\n\
        <ipxact:design xmlns:altera=\"a\" xmlns:ipxact=\"x\">\n\
        <ipxact:vendor>V</ipxact:vendor>\n<ipxact:library>sub</ipxact:library>\n<ipxact:name>sub</ipxact:name>\n\
        <ipxact:componentInstances></ipxact:componentInstances>\n<ipxact:vendorExtensions>\n\
        <altera:altera_system_parameters><ipxact:parameters>\
        <ipxact:parameter parameterId=\"logicalView\"><ipxact:name>logicalView</ipxact:name>\
        <ipxact:value>not/a/module.ip</ipxact:value></ipxact:parameter></ipxact:parameters></altera:altera_system_parameters>\n\
        <altera:modules>\n<altera:module altera:enabled=\"true\" altera:auto_export=\"false\">\n\
        <altera:entity_info><ipxact:vendor>V</ipxact:vendor>\n<ipxact:library>bridge_0</ipxact:library>\n\
        <ipxact:name>altera_generic_component</ipxact:name><ipxact:version>1.0</ipxact:version></altera:entity_info>\n\
        <altera:altera_module_parameters><ipxact:parameters>\
        <ipxact:parameter parameterId=\"liveModuleName\"><ipxact:name>liveModuleName</ipxact:name><ipxact:value>x</ipxact:value></ipxact:parameter>\n\
        <ipxact:parameter parameterId=\"logicalView\" type=\"string\"><ipxact:name>logicalView</ipxact:name>\n\
        <ipxact:value>../ip/sub/sub_bridge_0.ip</ipxact:value></ipxact:parameter>\
        </ipxact:parameters></altera:altera_module_parameters>\n</altera:module>\n\
        <altera:module altera:enabled=\"false\"><altera:entity_info><ipxact:library>off</ipxact:library>\
        <ipxact:name>k</ipxact:name></altera:entity_info></altera:module>\n</altera:modules>\n\
        <altera:connections>\n<altera:connection altera:kind=\"avalon\" altera:start=\"m.m0\" altera:end=\"bridge_0.s0\">\n\
        <altera:connection_parameter altera:parameter_name=\"baseAddress\" altera:parameter_value=\"0x4000\"></altera:connection_parameter>\n\
        </altera:connection>\n</altera:connections>\n\
        <altera:interface_mappings><altera:interface_mapping altera:name=\"s0\" altera:internal=\"bridge_0.s0\" altera:type=\"avalon\"></altera:interface_mapping></altera:interface_mappings>\n\
        </ipxact:vendorExtensions>\n</ipxact:design>\n";

    #[test]
    fn ip_xact_designs_read_like_systems() {
        let s = system(DESIGN);
        assert_eq!(s.name.as_ref().unwrap().value, "sub");
        assert_eq!(s.instances.len(), 2);
        let b = &s.instances[0];
        assert_eq!(b.name.value, "bridge_0");
        assert_eq!(&DESIGN[b.name.offset..b.name.offset + 8], "bridge_0");
        assert_eq!(b.kind.as_ref().unwrap().value, "altera_generic_component");
        assert_eq!(b.version.as_deref(), Some("1.0"));
        assert!(b.enabled);
        // The module's own logicalView, not the system parameter's.
        assert_eq!(b.view.as_ref().unwrap().value, "../ip/sub/sub_bridge_0.ip");
        assert!(!s.instances[1].enabled);
        assert_eq!(s.instances[1].view, None);
        assert_eq!(s.connections.len(), 1);
        let c = &s.connections[0];
        assert_eq!(c.kind.as_deref(), Some("avalon"));
        assert_eq!(c.end.as_ref().unwrap().value, "bridge_0.s0");
        assert_eq!(c.base_address.as_deref(), Some("0x4000"));
        assert_eq!(s.exports[0].name.value, "s0");
        assert_eq!(s.exports[0].internal.as_ref().unwrap().value, "bridge_0.s0");
        assert_eq!(s.exports[0].kind.as_deref(), Some("avalon"));
    }

    #[test]
    fn ip_xact_components_list_their_bus_interfaces() {
        for p in ["spirit", "ipxact"] {
            let src = format!(
                "<?xml version=\"1.0\" ?>\n<{p}:component xmlns:{p}=\"x\">\n  <{p}:vendor>V</{p}:vendor>\n  \
                 <{p}:library>sys_clk</{p}:library>\n  \
                 <{p}:name>sys_bridge</{p}:name>\n  <{p}:busInterfaces>\n    <{p}:busInterface>\n      \
                 <{p}:name>clk</{p}:name>\n      <{p}:busType {p}:vendor=\"altera\" {p}:name=\"clock\"></{p}:busType>\n      \
                 <{p}:portMaps><{p}:portMap><{p}:logicalPort><{p}:name>clk</{p}:name></{p}:logicalPort>\
                 <{p}:physicalPort><{p}:name>clk_phys</{p}:name></{p}:physicalPort></{p}:portMap></{p}:portMaps>\n    \
                 </{p}:busInterface>\n    <{p}:busInterface><{p}:name>m0</{p}:name></{p}:busInterface>\n  \
                 </{p}:busInterfaces>\n  <{p}:model><{p}:name>not_this</{p}:name></{p}:model>\n</{p}:component>\n",
            );
            let Parsed::Component(c) = parse(&src).unwrap() else {
                panic!("{p}");
            };
            let name = c.name.unwrap();
            assert_eq!(name.value, "sys_bridge");
            assert_eq!(&src[name.offset..name.offset + 10], "sys_bridge");
            assert_eq!(c.library.unwrap().value, "sys_clk");
            let ifs: Vec<(&str, Option<&str>)> = c
                .interfaces
                .iter()
                .map(|i| (i.name.value.as_str(), i.kind.as_deref()))
                .collect();
            assert_eq!(ifs, [("clk", Some("clock")), ("m0", None)]);
        }
    }

    #[test]
    fn escaped_values_are_decoded_and_not_literal() {
        let s = system("<system><module name=\"a&amp;b\" kind=\"k\"/></system>");
        let n = &s.instances[0].name;
        assert_eq!(n.value, "a&b");
        assert!(!n.literal);
        assert_eq!(n.offset_of(2), n.offset);
    }

    #[test]
    fn other_roots_are_reported_by_name() {
        assert_eq!(
            parse("<?xml version=\"1.0\"?><project xmlns:x=\"x\"/>").unwrap(),
            Parsed::Other {
                root: "project".into()
            }
        );
    }

    #[test]
    fn malformed_xml_is_an_error_not_a_guess() {
        for bad in [
            "",
            "<system><module name=\"a\"></system>",
            "<system>",
            "<system/><system/>",
            "<system><module name=\"a\" name=\"b\"/></system>",
            "<system><module name=\"&undefined;\"/></system>",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn doctype_entities_are_not_expanded() {
        let src = "<!DOCTYPE system [<!ENTITY x SYSTEM \"file:///etc/passwd\">]>\
                   <system><module name=\"&x;\" kind=\"k\"/></system>";
        assert!(parse(src).is_err());
    }
}
