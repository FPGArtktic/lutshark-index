.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Third-party software
====================

Linked Rust crates
------------------

All Rust dependencies are linked into the ``lutshark`` binary and are
restricted by ``deny.toml`` to licences compatible with both AGPL-3.0 and
the commercial licence: MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC,
Zlib, Unicode-3.0 and MPL-2.0. ``cargo deny check`` enforces this in CI.
Container images ship the generated attributions next to ``NOTICE``.

Notable components:

aws-lc-rs / aws-lc-sys
   Cryptography for TLS (ISC, Apache-2.0, MIT, BSD-3-Clause). Contains C
   and assembly code built from source.
rustls
   TLS protocol implementation (Apache-2.0 OR ISC OR MIT).
argon2
   Password hashing, RustCrypto (MIT OR Apache-2.0).
rusqlite, SQLite
   Database of the index (``rusqlite``, MIT). The ``bundled`` feature
   compiles the SQLite C library (public domain) into the binary, so the
   version is the same on every system and no system library is used
   (ADR-0007).
quick-xml
   Reader of Platform Designer ``.qsys`` files (MIT). No DTD processing,
   no external entities (ADR-0011).
axum, tokio, hyper
   HTTP server stack (MIT).

External programs
-----------------

None. lutshark-index does not run any external program. The planned
SystemVerilog backend may be a separate helper process (slang); if that is
chosen (ADR-0003), it will be recorded here with its licence. External
programs are not linked and therefore do not affect the licence of the
binary.

Documentation toolchain
-----------------------

The documentation is built with Sphinx and the furo theme
(``docs/requirements.txt``); its diagrams are rendered by Graphviz
(``dot``, Eclipse Public License 1.0) when the documentation is built.
None of these is part of the ``lutshark`` binary or the container image.
