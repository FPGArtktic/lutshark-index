// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis

//! The VHDL frontend on the fixtures in `tests/fixtures/vhdl`.

// Test helpers outside #[test] functions are not covered by
// `allow-unwrap-in-tests`; a failed unwrap here fails the test, as intended.
#![allow(clippy::unwrap_used, clippy::panic)]

use lutshark_hdl_vhdl::VhdlFrontend;
use lutshark_model::{
    CommitId, Confidence, CoverageStatus, Frontend, FrontendInput, FrontendOutput, Reference,
    ReferenceKind, ReferenceTarget, RepoPath, SourceFile, Symbol, SymbolKind,
};

fn fixture(name: &str) -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/vhdl/");
    std::fs::read(format!("{path}{name}")).unwrap()
}

fn input(files: &[(&str, Vec<u8>)]) -> FrontendInput {
    FrontendInput {
        projects: Vec::new(),
        commit: CommitId::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
        files: files
            .iter()
            .map(|(p, c)| SourceFile {
                path: RepoPath::new(*p).unwrap(),
                content: c.clone(),
            })
            .collect(),
    }
}

fn index() -> (FrontendInput, FrontendOutput) {
    let input = input(&[
        ("rtl/counter.vhd", fixture("counter.vhd")),
        ("rtl/top.vhd", fixture("top.vhd")),
        ("README.md", b"not vhdl\n".to_vec()),
    ]);
    let out = VhdlFrontend::new().index(&input).unwrap();
    assert_eq!(out.validate(&input), vec![]);
    (input, out)
}

fn symbol<'a>(out: &'a FrontendOutput, name: &str, kind: SymbolKind) -> &'a Symbol {
    out.symbols
        .iter()
        .find(|s| s.name == name && s.kind == kind)
        .unwrap_or_else(|| panic!("no {kind:?} {name}"))
}

fn refs_to<'a>(out: &'a FrontendOutput, s: &Symbol) -> Vec<&'a Reference> {
    out.references
        .iter()
        .filter(|r| matches!(&r.target, ReferenceTarget::Symbol { id } if *id == s.id))
        .collect()
}

fn lines(refs: &[&Reference], kind: ReferenceKind) -> Vec<u32> {
    let mut v: Vec<u32> = refs
        .iter()
        .filter(|r| r.kind == kind)
        .map(|r| r.location.start.line())
        .collect();
    v.sort_unstable();
    v
}

#[test]
fn every_file_is_reported() {
    let (_, out) = index();
    let status = |p: &str| {
        out.coverage
            .entries
            .iter()
            .find(|e| e.path.as_str() == p)
            .map(|e| e.status.clone())
            .unwrap()
    };
    assert_eq!(status("rtl/counter.vhd"), CoverageStatus::Indexed);
    assert!(matches!(
        status("README.md"),
        CoverageStatus::Skipped { .. }
    ));
    // The vendor component has no entity: not an analysis error, so the
    // file is fully indexed; the instance is an unresolved reference.
    assert_eq!(status("rtl/top.vhd"), CoverageStatus::Indexed);
}

#[test]
fn declarations_keep_their_names_kinds_and_parents() {
    let (_, out) = index();
    let counter = symbol(&out, "counter", SymbolKind::Entity);
    let q = symbol(&out, "q", SymbolKind::Port);
    assert_eq!(q.parent.as_ref(), Some(&counter.id));
    assert_eq!(q.location.start.line(), 16);
    assert_eq!(
        symbol(&out, "WIDTH", SymbolKind::Parameter).parent.as_ref(),
        Some(&counter.id)
    );
    symbol(&out, "rtl", SymbolKind::Architecture);
    symbol(&out, "cnt", SymbolKind::Net);
    symbol(&out, "IDLE", SymbolKind::Parameter);
    symbol(&out, "u_cnt", SymbolKind::Instance);
    // Component ports repeat the entity's and are not symbols.
    assert_eq!(
        out.symbols
            .iter()
            .filter(|s| s.kind == SymbolKind::Port && s.name == "clk")
            .count(),
        2,
        "clk of counter and of top only"
    );
}

#[test]
fn drivers_and_readers_are_told_apart() {
    let (_, out) = index();
    let cnt = symbol(&out, "cnt", SymbolKind::Net);
    let r = refs_to(&out, cnt);
    assert!(r.iter().all(|r| r.confidence == Confidence::Resolved));
    assert_eq!(lines(&r, ReferenceKind::Drive), [27, 29]);
    assert_eq!(lines(&r, ReferenceKind::Read), [29, 34]);

    // count is driven through the output port q of u_cnt, and read on the
    // right of the led assignment.
    let count = symbol(&out, "count", SymbolKind::Net);
    let r = refs_to(&out, count);
    let drive: Vec<_> = r
        .iter()
        .filter(|r| r.kind == ReferenceKind::Drive)
        .collect();
    assert_eq!(drive.len(), 1);
    assert_eq!(drive[0].location.start.line(), 41);
    assert_eq!(
        drive[0].detail.as_deref(),
        Some("driven by output port q of u_cnt")
    );
    assert_eq!(lines(&r, ReferenceKind::Read), [59]);

    // key is read through input ports.
    let key = symbol(&out, "key", SymbolKind::Port);
    let r = refs_to(&out, key);
    assert!(
        r.iter()
            .any(|r| r.detail.as_deref() == Some("read by input port rst of u_cnt")),
        "{r:#?}"
    );
    // led is driven by the concurrent assignment.
    assert_eq!(
        lines(
            &refs_to(&out, symbol(&out, "led", SymbolKind::Port)),
            ReferenceKind::Drive
        ),
        [59]
    );
    // The state register: driven in both branches, read by the case.
    let state = symbol(&out, "state", SymbolKind::Net);
    let r = refs_to(&out, state);
    assert_eq!(lines(&r, ReferenceKind::Drive), [53, 54]);
    assert_eq!(lines(&r, ReferenceKind::Read), [52]);
}

#[test]
fn instances_link_to_entities_and_vendor_components_stay_unresolved() {
    let (_, out) = index();
    let counter = symbol(&out, "counter", SymbolKind::Entity);
    let inst = lines(&refs_to(&out, counter), ReferenceKind::Instantiation);
    assert_eq!(inst, [40, 43], "entity instance and component instance");
    let comp = out
        .references
        .iter()
        .find(|r| r.kind == ReferenceKind::Instantiation && r.location.start.line() == 43)
        .unwrap();
    assert!(comp.detail.as_deref().unwrap().contains("bound by default"));
    let ram = out
        .references
        .iter()
        .find(|r| matches!(&r.target, ReferenceTarget::Unresolved { name } if name == "altsyncram"))
        .unwrap();
    assert_eq!(ram.kind, ReferenceKind::Instantiation);
    assert_eq!(ram.confidence, Confidence::Unresolved);
    assert_eq!(ram.location.start.line(), 46);
}

#[test]
fn unknown_libraries_are_unresolved_and_make_the_file_partial() {
    let src = b"library altera_mf;\nuse altera_mf.altera_mf_components.all;\n\
        entity e is end;\narchitecture a of e is begin end;\n"
        .to_vec();
    let input = input(&[("ip/e.vhd", src)]);
    let out = VhdlFrontend::new().index(&input).unwrap();
    assert_eq!(out.validate(&input), vec![]);
    let CoverageStatus::Partial { reason } = &out.coverage.entries[0].status else {
        panic!("{:?}", out.coverage.entries[0].status)
    };
    assert!(reason.contains("line 1"), "{reason}");
    assert!(
        out.references
            .iter()
            .any(|r| r.confidence == Confidence::Unresolved && r.detail.is_some()),
        "{:#?}",
        out.references
    );
}

#[test]
fn syntax_errors_are_partial_not_fatal() {
    let input = input(&[
        ("a.vhd", b"entity broken is port (x : in bit;\n".to_vec()),
        ("b.vhd", b"entity fine is end;\n".to_vec()),
    ]);
    let out = VhdlFrontend::new().index(&input).unwrap();
    assert_eq!(out.validate(&input), vec![]);
    assert!(matches!(
        out.coverage.entries[0].status,
        CoverageStatus::Partial { .. }
    ));
    assert_eq!(out.coverage.entries[1].status, CoverageStatus::Indexed);
    symbol(&out, "fine", SymbolKind::Entity);
}

#[test]
fn quartus_projects_map_files_into_their_libraries() {
    use lutshark_model::{Project, ProjectSource};
    // As in neorv32: the core is compiled into library neorv32 by the QSF
    // (-library), and the top uses it by that name.
    let pkg = b"package board_pkg is\n  constant LEDS : natural := 8;\nend package;\n".to_vec();
    let top = b"library neorv32;\nuse neorv32.board_pkg.all;\n\
        entity top is port (led : out bit_vector(LEDS - 1 downto 0)); end;\n\
        architecture a of top is begin led <= (others => '0'); end;\n"
        .to_vec();
    let mut with = input(&[("rtl/pkg.vhd", pkg.clone()), ("rtl/top.vhd", top.clone())]);
    with.projects = vec![Project {
        origin: lutshark_model::ProjectOrigin::Qsf {
            file: RepoPath::new("syn/de10.qsf").unwrap(),
        },
        top: Some("top".to_owned()),
        sources: vec![
            ProjectSource {
                path: RepoPath::new("rtl/pkg.vhd").unwrap(),
                library: Some("neorv32".to_owned()),
            },
            ProjectSource {
                path: RepoPath::new("rtl/top.vhd").unwrap(),
                library: None,
            },
        ],
        include_dirs: Vec::new(),
        defines: Vec::new(),
    }];
    let out = VhdlFrontend::new().index(&with).unwrap();
    assert_eq!(out.validate(&with), vec![]);
    let leds = symbol(&out, "LEDS", SymbolKind::Parameter);
    let uses = refs_to(&out, leds);
    assert!(
        uses.iter()
            .any(|r| r.location.path.as_str() == "rtl/top.vhd"
                && r.confidence == Confidence::Resolved),
        "{uses:#?}"
    );
    for e in &out.coverage.entries {
        assert_eq!(e.status, CoverageStatus::Indexed, "{e:?}");
    }

    // Without the project the library is unknown: reported, not guessed.
    let without = input(&[("rtl/pkg.vhd", pkg), ("rtl/top.vhd", top)]);
    let out = VhdlFrontend::new().index(&without).unwrap();
    let top_status = &out
        .coverage
        .entries
        .iter()
        .find(|e| e.path.as_str() == "rtl/top.vhd")
        .unwrap()
        .status;
    assert!(
        matches!(top_status, CoverageStatus::Partial { .. }),
        "{top_status:?}"
    );
}

#[test]
fn files_outside_projects_use_the_libraries_the_projects_name() {
    use lutshark_model::{Project, ProjectSource};
    // As in neorv32-setups: a Quartus board puts the core into library
    // neorv32; a board of another toolchain (no QSF) uses it by that name.
    let pkg = b"package board_pkg is\n  constant LEDS : natural := 8;\nend package;\n".to_vec();
    let other = b"library neorv32;\nuse neorv32.board_pkg.all;\n\
        entity lattice_top is port (led : out bit_vector(LEDS - 1 downto 0)); end;\n\
        architecture a of lattice_top is begin led <= (others => '0'); end;\n"
        .to_vec();
    let mut with = input(&[("core/pkg.vhd", pkg), ("boards/lattice/top.vhd", other)]);
    with.projects = vec![Project {
        origin: lutshark_model::ProjectOrigin::Qsf {
            file: RepoPath::new("boards/de10/de10.qsf").unwrap(),
        },
        top: None,
        sources: vec![ProjectSource {
            path: RepoPath::new("core/pkg.vhd").unwrap(),
            library: Some("neorv32".to_owned()),
        }],
        include_dirs: Vec::new(),
        defines: Vec::new(),
    }];
    let out = VhdlFrontend::new().index(&with).unwrap();
    assert_eq!(out.validate(&with), vec![]);
    let leds = symbol(&out, "LEDS", SymbolKind::Parameter);
    assert!(
        refs_to(&out, leds)
            .iter()
            .any(|r| r.location.path.as_str() == "boards/lattice/top.vhd"),
        "{:#?}",
        out.references
    );
    for e in &out.coverage.entries {
        assert_eq!(e.status, CoverageStatus::Indexed, "{e:?}");
    }
}

fn instance_target<'a>(out: &'a FrontendOutput, path: &str) -> &'a Reference {
    out.references
        .iter()
        .find(|r| r.location.path.as_str() == path && r.kind == ReferenceKind::Instantiation)
        .unwrap_or_else(|| panic!("no instantiation in {path}: {:#?}", out.references))
}

#[test]
fn board_copies_of_a_unit_bind_to_the_copy_of_their_board() {
    // As in neorv32-setups: two boards of toolchains without a QSF each
    // carry their own memory entity next to their top.
    let mem = |w: u8| {
        format!("entity imem is port (a : in bit); end;\narchitecture r{w} of imem is begin end;\n")
            .into_bytes()
    };
    let top = |name: &str| {
        format!(
            "entity {name} is port (x : in bit); end;\narchitecture a of {name} is\nbegin\n  \
             u : entity work.imem port map (a => x);\nend;\n"
        )
        .into_bytes()
    };
    let with = input(&[
        ("osflow/ice40/imem.vhd", mem(1)),
        ("osflow/ice40/top.vhd", top("ice40_top")),
        ("radiant/up5k/imem.vhd", mem(2)),
        ("radiant/up5k/top.vhd", top("up5k_top")),
    ]);
    let out = VhdlFrontend::new().index(&with).unwrap();
    assert_eq!(out.validate(&with), vec![]);
    for (top, mem) in [
        ("osflow/ice40/top.vhd", "osflow/ice40/imem.vhd"),
        ("radiant/up5k/top.vhd", "radiant/up5k/imem.vhd"),
    ] {
        let r = instance_target(&out, top);
        assert_eq!(r.confidence, Confidence::Resolved, "{r:?}");
        let ReferenceTarget::Symbol { id } = &r.target else {
            panic!("{r:?}");
        };
        assert!(id.as_str().contains(mem), "{top} binds to {id:?}");
    }
    for e in &out.coverage.entries {
        assert_eq!(e.status, CoverageStatus::Indexed, "{e:?}");
    }
}

#[test]
fn copies_nothing_separates_leave_their_uses_unresolved() {
    let mem = b"entity imem is port (a : in bit); end;\narchitecture r of imem is begin end;\n";
    let with = input(&[
        ("rtl/imem_a.vhd", mem.to_vec()),
        ("rtl/imem_b.vhd", mem.to_vec()),
        (
            "rtl/top.vhd",
            b"entity top is port (x : in bit); end;\narchitecture a of top is\nbegin\n  \
              u : entity work.imem port map (a => x);\nend;\n"
                .to_vec(),
        ),
    ]);
    let out = VhdlFrontend::new().index(&with).unwrap();
    assert_eq!(out.validate(&with), vec![]);
    let r = instance_target(&out, "rtl/top.vhd");
    assert_eq!(r.confidence, Confidence::Unresolved, "{r:?}");
    assert!(
        r.detail
            .as_deref()
            .unwrap_or("")
            .contains("2 primary units named imem"),
        "{r:?}"
    );
}

#[test]
fn a_link_that_differs_between_builds_names_its_build() {
    use lutshark_model::{Project, ProjectOrigin, ProjectSource};
    let mem = b"entity imem is port (a : in bit); end;\narchitecture r of imem is begin end;\n";
    let top = b"entity top is port (x : in bit); end;\narchitecture a of top is\nbegin\n  \
                u : entity work.imem port map (a => x);\nend;\n";
    let mut with = input(&[
        ("core/top.vhd", top.to_vec()),
        ("a/imem.vhd", mem.to_vec()),
        ("b/imem.vhd", mem.to_vec()),
    ]);
    let project = |qsf: &str, imem: &str| Project {
        origin: ProjectOrigin::Qsf {
            file: RepoPath::new(qsf).unwrap(),
        },
        top: None,
        sources: [imem, "core/top.vhd"]
            .iter()
            .map(|p| ProjectSource {
                path: RepoPath::new(*p).unwrap(),
                library: None,
            })
            .collect(),
        include_dirs: Vec::new(),
        defines: Vec::new(),
    };
    with.projects = vec![
        project("a/a.qsf", "a/imem.vhd"),
        project("b/b.qsf", "b/imem.vhd"),
    ];
    let out = VhdlFrontend::new().index(&with).unwrap();
    assert_eq!(out.validate(&with), vec![]);
    let at_top: Vec<&Reference> = out
        .references
        .iter()
        .filter(|r| {
            r.location.path.as_str() == "core/top.vhd" && r.kind == ReferenceKind::Instantiation
        })
        .collect();
    assert_eq!(at_top.len(), 2, "{at_top:#?}");
    for (r, qsf, mem) in [
        (at_top[0], "a/a.qsf", "a/imem.vhd"),
        (at_top[1], "b/b.qsf", "b/imem.vhd"),
    ] {
        assert_eq!(r.confidence, Confidence::Resolved);
        assert!(
            matches!(&r.target, ReferenceTarget::Symbol { id } if id.as_str().contains(mem)),
            "{r:?}"
        );
        assert!(
            r.detail
                .as_deref()
                .unwrap_or("")
                .ends_with(&format!("in Quartus project {qsf}")),
            "{r:?}"
        );
    }
}

#[test]
fn components_bind_in_the_library_of_their_unit() {
    use lutshark_model::{Project, ProjectOrigin, ProjectSource};
    // neorv32_top (library neorv32) instantiates component imem; another
    // board has its own imem in work. Default binding looks in neorv32.
    let mem = b"entity imem is port (a : in bit); end;\narchitecture r of imem is begin end;\n";
    let top = b"entity top is port (x : in bit); end;\narchitecture a of top is\n  \
                component imem is port (a : in bit); end component;\nbegin\n  \
                u : imem port map (a => x);\nend;\n";
    let mut with = input(&[
        ("core/top.vhd", top.to_vec()),
        ("core/imem.vhd", mem.to_vec()),
        ("board/imem.vhd", mem.to_vec()),
    ]);
    with.projects = vec![Project {
        origin: ProjectOrigin::Qsf {
            file: RepoPath::new("syn/a.qsf").unwrap(),
        },
        top: None,
        sources: ["core/imem.vhd", "core/top.vhd"]
            .iter()
            .map(|p| ProjectSource {
                path: RepoPath::new(*p).unwrap(),
                library: Some("neorv32".to_owned()),
            })
            .collect(),
        include_dirs: Vec::new(),
        defines: Vec::new(),
    }];
    let out = VhdlFrontend::new().index(&with).unwrap();
    assert_eq!(out.validate(&with), vec![]);
    let at_top: Vec<&Reference> = out
        .references
        .iter()
        .filter(|r| {
            r.location.path.as_str() == "core/top.vhd" && r.kind == ReferenceKind::Instantiation
        })
        .collect();
    assert_ne!(at_top.len(), 0);
    for r in at_top {
        assert_eq!(r.confidence, Confidence::Resolved, "{r:?}");
        assert!(
            matches!(&r.target, ReferenceTarget::Symbol { id } if id.as_str().contains("core/imem.vhd")),
            "{r:?}"
        );
    }
}
