.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0013: VHDL frontend on vhdl_lang
====================================

:Status: accepted
:Date: 2026-11-22

Context
-------

Until now VHDL was covered by the lexical index only (ADR-0005): every
link ``heuristic``, drivers and readers not told apart, which leaves
reference scenarios 2 and 3 half answered. The owner asked for the
semantic VHDL frontend next, on the recommended backend ``vhdl_lang``
(rust_hdl, MPL-2.0, pure Rust, in process).

A spike on a real Quartus design (DE10-Lite SDRAM controller, 28 VHDL
files including generated IP) showed:

* analysis of the design with the libraries takes about 35 ms;
* ``vhdl_lang`` needs the libraries ``std`` and ``ieee`` as VHDL source.
  Without ``std`` it **panics**; without ``ieee`` every ``std_logic`` is
  unresolved;
* its public API takes repository sources from memory
  (``Source::inline``, ``Project::update_source``) but puts them into
  library ``work`` only; a source can be placed in another library only
  through a configuration whose file names must exist on disk;
* name resolution gives the declaration of every name, not whether a use
  drives or reads it.

Decision
--------

``lutshark-hdl-vhdl`` analyses all VHDL files of a commit together with
``vhdl_lang`` 0.88.

Libraries
   ``std`` and ``ieee`` (IEEE 1076-2008) are shipped with lutshark,
   unmodified from rust_hdl ``v0.88.0``: ``std`` under MPL-2.0, ``ieee``
   under Apache-2.0, both on the licence allow-list. They are files read
   by ``vhdl_lang`` through its configuration from a read-only directory:
   ``/usr/share/lutshark/vhdl_libraries`` in the image, the source tree in
   development builds. This is the one exception to "frontends do no I/O":
   the files belong to lutshark, never to the repository, which still
   reaches the analyser from memory only. The Synopsys packages
   (``std_logic_arith``, ``std_logic_unsigned``) carry a permission notice
   that is not on the allow-list, the VITAL packages no licence statement;
   neither is shipped, and names from them are unresolved. The owner
   decided (2026-11-22) that packages with incompatible licences are not
   shipped at all.
Library mapping
   Files a Quartus project lists are analysed per project, in the
   libraries its QSF/QIP names (``-library``), see ADR-0014. Files no
   project lists go into ``work``; library names they use that no file
   provides are unresolved, with the analyser's message.
Symbols
   Declarations in repository files: entities, architectures, packages,
   ports (parent: the entity), generics and constants (``parameter``),
   signals (``net``), variables, types, subprograms, enumeration literals
   (``parameter``, like C enumerators) and instance labels. Ports and
   generics of component declarations repeat the entity's and are not
   symbols.
References and confidence
   Uses resolved by VHDL scoping and visibility are ``resolved``. Uses of
   declarations in ``std``/``ieee`` are not listed (not part of the design
   under evaluation). Names ``vhdl_lang`` cannot resolve are
   ``unresolved`` with its message. A component instance is linked to the
   entity of the same name in ``work`` (VHDL default binding); with none
   or several it stays unresolved.
Drivers and readers
   A walk over the syntax tree (parsed again with ``VHDLParser``) collects
   assignment targets (signal, variable, force, release; inside processes,
   subprograms, ``if``/``case``/loops, blocks, generates) and port map
   actuals with their formals. A use at a target is ``drive``; an actual
   is ``drive`` for an ``out``/``buffer`` port, ``read`` for ``in``,
   ``port connection`` for ``inout``/``linkage`` or positional
   association, with the port and instance in the detail; any other use
   of an object is ``read``, other uses ``use``.
Robustness
   ``vhdl_lang`` is not safe against hostile input. A sized bit-string
   literal (``2000000000X"0"``, 70 bytes of text) makes it allocate the
   requested number of bits; an encrypted Quartus IP file with a ``.vhd``
   name made it allocate gigabytes on the first deployment and took a
   server's memory. A failed allocation aborts the process, so catching
   panics is not enough. Therefore:

   * the server runs the VHDL frontend in a helper process, the
     ``lutshark`` binary itself (``lutshark frontend hdl-vhdl``), which
     limits its own address space (3 GiB) and CPU time (120 s) with
     ``setrlimit`` before reading its input, and is killed after 180 s of
     wall-clock time. Input and output are the frontend's JSON schema on
     stdin and stdout, validated like any frontend output. When the helper
     dies or overruns, the VHDL files of that commit are ``failed`` with
     the reason; the server keeps running. This is no new external
     program: it is the same binary, isolated;
   * files that look binary (a NUL byte, or more than 1 % control
     characters) are ``skipped`` as binary or encrypted content before
     analysis;
   * a panic inside the helper is still caught and reported ``failed``;
   * files with analysis errors are ``partial`` with the first error;
   * without the library directory the frontend accepts no file and VHDL
     stays with the lexical index;
   * the output is sorted by position, because ``vhdl_lang`` analyses in
     parallel.
Order and other languages
   The VHDL frontend is offered files before the lexical index. Because
   instantiations across languages were linked inside the lexical index
   before, ``lutshark-web`` links an instantiation left unresolved by one
   frontend to the only module or entity of that name in another
   frontend's output, ``heuristic``, with the detail saying so.

Consequences
------------

* VHDL links are ``resolved`` where the analysis resolves them, and the
  identifier page can list drivers and readers separately for VHDL.
* Mixed Verilog/VHDL designs keep their cross-language instantiation
  links at the same confidence as before.
* The image grows by the libraries (1.4 MB) and the binary by
  ``vhdl_lang``; indexing a commit with VHDL starts one helper process.
* A hostile repository can still make the VHDL analysis of a commit fail
  (reported, never silent), but no longer exhaust the server.
* A ``vhdl_lang`` upgrade brings a matching library release; both are
  updated together.

Alternatives considered
-----------------------

* Patching ``vhdl_lang`` to place in-memory sources into named libraries,
  keeping everything in memory: rejected for now, it means carrying a fork
  of 80,000 lines (``deny.toml`` does not allow git sources). Worth
  proposing upstream.
* Writing the libraries to a temporary directory at start: the root file
  system of the container is read-only, and it gains nothing over
  shipping them as files.
