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
typst, typst-layout, typst-pdf
   Typesetting of PDF reports in process (Apache-2.0, ADR-0012). Two
   dependencies are allowed as single-crate exceptions in ``deny.toml``
   and ``about.toml``: ``roman-numerals-rs`` (0BSD OR CC0-1.0) and the
   build-time ``ar_archive_writer`` (Apache-2.0 WITH LLVM-exception).
quick-xml
   Reader of Platform Designer ``.qsys`` files (MIT). No DTD processing,
   no external entities (ADR-0011).
axum, tokio, hyper
   HTTP server stack (MIT).

Fonts
-----

Compiled into the binary for PDF reports and embedded (as subsets) in
every PDF:

Roboto (Regular, Bold, Italic, Bold Italic)
   Release 2017-08-02 as packaged by Debian (``fonts-roboto-unhinted``),
   Copyright 2015 Google Inc., Apache License 2.0.
Go Mono (Regular, Bold)
   The Go fonts by Bigelow & Holmes as packaged by Debian (``fonts-go``),
   BSD-3-Clause.

The licence texts are in ``crates/lutshark-pdf/fonts/`` and, in container
images, in ``/usr/share/doc/lutshark/fonts/``. Fonts under the SIL Open
Font License were deliberately not used (owner decision, ADR-0012).

VHDL standard libraries
-----------------------

The VHDL frontend analyses designs together with the libraries ``std``
and ``ieee`` of IEEE 1076-2008, taken unmodified from rust_hdl tag
``v0.88.0`` (``vhdl_libraries/``, ADR-0013). They are files, not code
linked into the binary; the image installs them read-only in
``/usr/share/lutshark/vhdl_libraries``.

``std/`` (``standard``, ``textio``, ``env``)
   rust_hdl, Copyright (c) 2018 Olof Kraigher and contributors, Mozilla
   Public License 2.0 (``std/LICENSE-MPL-2.0``).
``ieee2008/``
   IEEE P1076 working group packages, Copyright 2019 IEEE P1076 WG
   Authors, Apache License 2.0 (``ieee2008/LICENSE-APACHE-2.0``).

rust_hdl also ships the Synopsys packages (``std_logic_arith``,
``std_logic_unsigned``, ...) under a Synopsys permission notice that is
not on the licence allow-list, and the VITAL packages without a licence
statement. Neither is included (packages with licences incompatible
with AGPL-3.0 and the commercial licence are never shipped); names from
them stay unresolved in the index.

External programs
-----------------

slang
   Verilog/SystemVerilog compiler by Michael Popoloski, MIT licence
   (``/usr/share/doc/lutshark/slang-LICENSE`` in the image). Version 12.2,
   built from the source tarball pinned by checksum in the
   ``Containerfile``; installed as ``/usr/local/bin/slang``. The Verilog
   frontend runs it as a separate process inside its resource-limited
   helper (ADR-0003); it is not linked into ``lutshark``.

External programs are not linked and therefore do not affect the licence
of the binary. lutshark runs no other program; in particular never
``tclsh``, ``quartus_*`` or a shell on repository content.

Documentation toolchain
-----------------------

The documentation is built with Sphinx and the furo theme
(``docs/requirements.txt``); its diagrams are rendered by Graphviz
(``dot``, Eclipse Public License 1.0) when the documentation is built.
None of these is part of the ``lutshark`` binary or the container image.
