.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0003: SystemVerilog backend
===============================

:Status: accepted
:Date: 2026-11-20, decided 2026-11-22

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

slang, chosen by the owner (2026-11-22), as a helper process. With it the
owner approved slang as an external program in the sense of the project
rules; it is the only one.

Process and files
   ``lutshark-hdl-verilog`` (Cargo feature ``slang``) writes the
   Verilog/SystemVerilog files of a commit into a private directory
   (mode 0700) below ``$TMPDIR``, with their repository paths, runs
   ``slang --ast-json - --ast-json-source-info --diag-json ...`` there and
   removes the directory afterwards. Every directory with a source file is
   an include directory; ``.vh``/``.svh`` files are only included, not
   compiled. ``--ignore-unknown-modules`` keeps elaborating around missing
   vendor IP. This is the second exception to "frontends do no I/O" (after
   the VHDL libraries, ADR-0013): repository content does reach the disk,
   but only a temporary directory of the isolated helper, never the
   repository or anything shared.
Isolation
   Like the VHDL frontend, the server runs it as ``lutshark frontend
   hdl-verilog`` with address-space and CPU limits, which slang inherits;
   the helper kills slang after 150 s, the server the helper after 180 s.
   The container needs a writable ``/tmp`` (a ``tmpfs`` in
   ``compose.yaml``).
Binary
   slang 12.2, built in the ``Containerfile`` from the source tarball
   pinned by checksum, with libstdc++ linked statically for the distroless
   runtime image; installed as ``/usr/local/bin/slang``. Found also through
   ``LUTSHARK_SLANG`` or ``PATH``. Without it the frontend accepts no file
   and Verilog stays with the lexical index (ADR-0005).
Conversion
   slang elaborates every instance, so declarations are identified by
   kind, file, line, column and name, and references are deduplicated.
   Symbols: module and interface definitions, ports (parent: their
   module; the net behind an ANSI port is the port), nets, variables,
   parameters, subroutines, instances. Every name use is ``resolved``. A
   use is ``drive`` as an assignment target (not the index of a select) or
   connected to an ``Out`` port, ``read`` when connected to an ``In`` port
   or anywhere else, ``port connection`` for ``InOut``/``Ref`` ports and
   for ports of unknown modules; the port and instance are in the detail.
   An instance of a module slang does not have is an unresolved
   instantiation of that name, and the names of its ports are unresolved
   uses at the connection, so that the cross-language and Platform
   Designer passes can link them (a generated system module, a VHDL
   entity). A file with slang errors is ``partial`` with the first error;
   binary files (encrypted IP) are skipped.
Several projects in one repository
   All files of a commit are compiled together. A repository with several
   Quartus projects often defines the same module once per project
   (``fpga``, ``fpga_core`` per board); slang reports the duplicate and
   keeps one definition. Instances of such a module are therefore
   ``unresolved`` with that reason, and their port connections are port
   connections without a claimed direction, never a binding that slang
   chose arbitrarily. Compiling each Quartus project with its own file
   list (from the QSF) is the planned improvement.

Consequences
------------

* Verilog links are ``resolved``, with drivers and readers, as the VHDL
  ones (ADR-0013); reference scenario 2 is answered for both languages.
* The image contains a second binary (about 13 MB) and builds it from
  source (a few minutes); CI installs the release binary pinned by
  checksum to run the frontend's tests.
* Positions of unknown modules' port names are those of their
  connections: slang does not report the position of the formal.
