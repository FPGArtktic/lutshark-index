.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0016: Builds without a Quartus project
==========================================

:Status: accepted
:Date: 2026-11-22

Context
-------

ADR-0014 compiles each Quartus project (QSF) on its own and splits the
remaining files by directory where copies of a design unit diverge. That
directory rule is a guess about the build. Two kinds of repositories
describe their builds elsewhere:

* verilog-ethernet lists the files of each of its ~30 boards in a
  Makefile, declaratively: ``SYN_FILES += lib/eth/rtl/eth_mac_10g.v``,
  where ``lib/eth`` is a symbolic link of the repository to its root;
* neorv32-setups builds its osflow boards with GNU make: the memory files
  are chosen in recipes with ``$(eval ...)``, per board and design,
  passed through recursive ``make`` calls, the core file list is read
  with ``$(shell cat ...)``, and the VHDL library ``neorv32`` is a GHDL
  option in a recipe. The files of a board are only known while make
  runs, and depend on the ``BOARD`` and design given on its command line.

Running make is out of the question: repositories are hostile input and
make runs shell commands (CLAUDE.md, principle 5). Evaluating GNU make in
a sandbox (variables, functions, conditionals, recipes, recursive make,
a shell subset) would be a second interpreter on hostile input and would
still have to guess the board and design. The owner chose (2026-11-22)
to read declarative Makefiles statically and to let an administrator
declare the builds that cannot be read.

Decision
--------

The new crate ``lutshark-build`` provides both; the indexer adds their
builds to the Quartus projects in ``FrontendInput::projects``. A build
records where it was described (``ProjectOrigin``: QSF, Makefile or
declared).

Makefiles
   ``Makefile``, ``makefile``, ``GNUmakefile`` and ``*.mk`` are read as
   text, never run. Only top-level assignments (``=``, ``:=``, ``::=``,
   ``:::=``, ``?=``, ``+=``, also after ``export``/``override``) are
   read, with references to variables of the same file. Make functions
   (``$(shell)``, ``$(wildcard)``, ...), substitution references,
   automatic variables and variables not assigned in the file are not
   evaluated: words containing them are left out. Assignments inside
   conditionals, ``define`` blocks, ``!=`` and recipes make the variable
   unknown, because its value depends on how make is invoked; an append
   (``+=``) inside a conditional only adds words, so the words outside it
   stay known and the note says that more may be added. The words
   that name Verilog or SystemVerilog files of the commit are one build;
   VHDL files are not taken, because Makefiles give VHDL libraries only
   as tool options in recipes. Paths are relative to the Makefile's
   directory or to its parent, whichever names more files of the commit
   (verilog-ethernet's ``fpga/fpga/Makefile`` lists files of ``fpga/``
   for a tool run in ``fpga/fpga/``). The coverage report lists each
   Makefile that gave a build as *partial*, with the variables used, the
   base directory, the files named but missing and the words not
   evaluated; the *Index completeness* page shows a Makefile read without
   gaps as a *build file* (by design) and one with gaps as *incomplete*.
Declared builds
   ``[[repos.builds]]`` in the configuration names a project, a build
   name, an optional top, include directories, macros and file groups
   with an optional VHDL library, path patterns (``*``, ``?``, ``**``)
   and exclusions. Patterns must be relative repository paths without
   ``..``; the configuration is refused otherwise. A build applies to
   every version of its project; a version without some files builds
   without them. The digest of a project's declared builds is part of
   the indexer's version, so changing them indexes the project again.
Paths
   Paths in build descriptions (also those of QSF and QIP files) are
   resolved against the commit only: exactly, then through the symbolic
   links of the commit (targets as recorded in git, at most 16 hops,
   never leaving the repository), then by letter case when exactly one
   file matches. The git walk now reports every symbolic link with its
   target (at most 1024 bytes); nothing follows links on a file system.

Consequences
------------

* verilog-ethernet's boards are compiled with their real file lists
  instead of the directory rule; testbench Makefiles (cocotb
  ``VERILOG_SOURCES``) are builds too.
* Builds that only running make would reveal (osflow) stay with the
  directory rule until an administrator declares them; the declaration
  is the auditor's statement about the build, and every file of it is
  compiled as declared.
* A commit indexed under two projects with different declared builds
  gets the builds of whichever project indexed it first; the index is
  keyed by commit (ADR-0007).
* No program is run, nothing is fetched; the Makefile reader has limits
  on reference depth and expansion size.
