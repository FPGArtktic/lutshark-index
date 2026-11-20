.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0005: Lexical identifier index until the semantic frontends exist
=====================================================================

:Status: accepted
:Date: 2026-11-20

Context
-------

Users expect the core of Bootlin Elixir now: click any identifier in a
file and see where it is declared and used, across every version. The
semantic frontends (ADR-0003 for SystemVerilog, ``vhdl_lang`` for VHDL, the
Tcl sandbox of ADR-0002) will take time. The owner asked for the
cross-referencer to be usable before they exist.

Decision
--------

Add ``lutshark-lexical``, a frontend that works like Elixir and ctags:

* Verilog/SystemVerilog, VHDL and Tcl-based files are tokenised; the same
  tokens drive syntax colouring in the UI.
* Declarations are recognised by keyword patterns (modules, interfaces,
  packages, entities, architectures, ports, nets, variables, parameters,
  functions, macros, instances); every other identifier is a mention.
* Mentions are linked to declarations of the same name, case-insensitively:
  same file first, then the whole commit; instantiations only to modules,
  entities and interfaces.
* Confidence is ``heuristic`` when exactly one declaration fits and
  ``unresolved`` otherwise, with the reason ("no declaration found",
  "ambiguous: N declarations"). Nothing is ``resolved`` or ``exact``.
* Tcl-based files (SDC, QSF, QIP, ``_hw.tcl``) only yield *mentions* of
  names. No command is interpreted and no constraint relation is claimed;
  ADR-0002 still holds for their meaning.
* Every file gets coverage ``partial`` with the reason that only a lexical
  index was built.
* The lexical frontend runs first; when a semantic frontend for a language
  exists it will take those files and the lexical index remains for
  highlighting and as a fallback.

Consequences
------------

* The UI offers clickable cross-references for every indexed version, with
  the confidence of every link visible.
* Preprocessor conditionals, generate blocks, hierarchical names and
  overloading are not understood; auditors must treat links as leads.
* No new dependency: the lexers are small hand-written Rust.
