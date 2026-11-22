.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0014: Compiling HDL per Quartus project
===========================================

:Status: accepted
:Date: 2026-11-22

Context
-------

The semantic HDL frontends (slang, ADR-0003; ``vhdl_lang``, ADR-0013)
compiled all files of a commit as one design. Repositories often hold
several projects:

* verilog-ethernet has about thirty board designs, each with its own
  ``fpga`` and ``fpga_core``. slang reported every second copy as a
  duplicate; the instances of those modules could only be reported as
  unresolved, and the other boards were not elaborated at all;
* neorv32-setups compiles the processor into library ``neorv32``
  (``set_global_assignment -name VHDL_FILE ... -library neorv32``); with
  every file in ``work``, each ``library neorv32`` was unresolved.

Quartus knows which files belong together: the QSF lists them (directly
or through QIP files), with their libraries, include directories and
macros. Not every repository uses that: verilog-ethernet generates its
file lists from Makefiles.

Decision
--------

Projects
   ``lutshark-tcl`` reads the Quartus projects of a commit from its QSF
   and QIP files, evaluated in the sandbox: ``VERILOG_FILE``,
   ``SYSTEMVERILOG_FILE`` and ``VHDL_FILE`` (with ``-library``),
   ``QIP_FILE`` (recursively, each once), ``SEARCH_PATH``,
   ``VERILOG_MACRO`` and ``TOP_LEVEL_ENTITY``. Paths are relative to the
   naming file; ``/``-rooted ones come from ``quartus(qip_path)`` and are
   relative to the repository root (ADR-0006 amendment, which also adds
   ``file join``). Files outside the repository or not in the commit are
   left out. The indexer passes the projects to every frontend in
   ``FrontendInput::projects`` (``lutshark_model::Project``), also across
   the process boundary of the isolated helper.
Verilog
   Each project with Verilog sources is one slang compilation with its
   sources, its ``SEARCH_PATH`` directories first and its macros. Files no
   project lists are compiled together; if that compilation reports
   modules defined more than once, they are compiled again split at the
   directory where the copies diverge (``example/DE5-Net/``), each such
   root with the files outside every root. Copies nothing separates keep
   the rule of ADR-0003: their instances are unresolved.
VHDL
   Each project with VHDL sources is one ``vhdl_lang`` analysis with its
   files in their libraries. ``vhdl_lang`` maps files into named libraries
   only through a configuration naming files on disk, so the files are
   written into a private temporary directory of the isolated helper
   first; files without ``-library`` go into a library of their own
   (``vhdl_lang`` refuses a library called ``work``, which is only the
   alias of a unit's own library). Files no project lists are analysed
   together; when the projects agree on a library for a file (as the
   Quartus boards of neorv32-setups put the processor into ``neorv32``),
   that analysis has the file in that library too, so that boards of other
   toolchains, which have no QSF, resolve ``library neorv32`` the way the
   repository itself declares it. Without such libraries the analysis is
   in memory, in ``work``, as before.

   When that analysis has a primary unit declared in more than one file
   of a library (an iCE40 ``neorv32_imem`` of an ``osflow`` board next to
   the one of a ``radiant`` board), the directories where the copies'
   paths diverge become roots, as for Verilog, but compared pairwise and
   keeping the innermost roots, so that boards side by side under one
   directory (``radiant/UPduino_v3/``, ``radiant/iCEBreaker/``) stay
   apart. Each root is analysed with all files except the other copies of
   the units it has a copy of, and only its own files' results are kept;
   the files under no root keep the analysis with every file. Shared code
   is thus never left out of a board's analysis. Uses of a unit that is
   still declared more than once in its library are unresolved: the
   analyser keeps one declaration, which says nothing about the one the
   design uses (the rule of ADR-0003 for Verilog modules).
Merging
   Symbols are identified by position, so the same declaration found by
   several compilations is one symbol; references are deduplicated by
   position, target and kind. A shared file may therefore carry
   references to different definitions from different projects, each
   true for its project; where one position has references to different
   targets, the detail of each names the builds it was found in (``in
   Quartus project syn/a.qsf``, ``in declared build ...``), so that two
   resolved links on one line are not read as a contradiction. A file's
   errors are collected from every compilation it took part in.

Consequences
------------

* Each board of a multi-project repository is elaborated with its own
  modules; VHDL library clauses resolve where the QSF names the library.
* Shared files are compiled once per project; indexing a commit with many
  projects takes correspondingly longer, inside the limits of the
  isolated helper.
* Projects described only by Makefiles or vendor scripts are covered by
  the directory rule, not by their real file lists.
