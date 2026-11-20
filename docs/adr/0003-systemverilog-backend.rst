.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0003: SystemVerilog backend
===============================

:Status: proposed (open)
:Date: 2026-11-20

Context
-------

The Verilog/SystemVerilog frontend needs a parser. Answers such as "which
instance port does this wire connect to" depend on parameters, generate
blocks and hierarchical names, which only full elaboration resolves.

Options
-------

slang as a helper process
   A complete SystemVerilog compiler (C++) that elaborates the design and
   can dump its AST as JSON (``--ast-json``). Pros: full language support,
   elaboration, high confidence (``resolved``) results. Cons: C++ binary to
   build and ship, a separate process boundary, JSON schema of the AST to
   track, licence (MIT) to record in :doc:`../admin/third-party`.

sv-parser in process
   A pure-Rust SystemVerilog parser. Pros: no external process, fits the
   Rust toolchain. Cons: parsing only, no elaboration, so many references
   would be ``heuristic``; preprocessing and large designs need evaluation.

Decision
--------

Not decided. Until it is:

* the frontend implements ``Frontend`` and reports every file as
  ``skipped`` (``not implemented``);
* neither backend is a dependency of any crate other than
  ``lutshark-hdl-verilog``, and only behind a Cargo feature;
* no code or documentation assumes the outcome.

The decision is expected after the first trial on a real Quartus project.
