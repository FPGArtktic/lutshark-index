.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Concepts
========

lutshark-index is built for auditors. Its output must be trustworthy, so it
says how sure it is about every link and what it did not look at.

Symbols and references
----------------------

A *symbol* is a named declaration: a module, entity, port, net, parameter,
instance, SDC clock or Platform Designer component. A *reference* is a use
of a symbol at a source location: an instantiation, a driver, a read, a port
connection, an ``include``, a constraint or an export.

Every location is a repository-relative path with a 1-based line and column,
shown as ``file:line:column``.

Confidence levels
-----------------

Every reference carries exactly one confidence level. From most to least
trusted:

``exact``
   The relation is written literally at this location, for example
   ``set_location_assignment PIN_A1 -to clk``.

``resolved``
   Found by semantic resolution the frontend fully understood (scoping,
   library mapping, parameter evaluation).

``heuristic``
   Chosen by a heuristic, for example name matching without elaboration.
   It may be wrong; verify it.

``unresolved``
   The target could not be determined. The reference is still listed with
   the name as written, so nothing is hidden.

A level is never upgraded without a semantic reason. Treat ``heuristic`` and
``unresolved`` results as leads, not findings.

.. graphviz::
   :caption: Where each confidence level comes from today.
   :alt: Diagram mapping the Tcl sandbox, the indexer and the lexical
         index to the confidence levels they produce.

   digraph confidence {
     rankdir=LR;
     node [width=1.6];
     tcl [label="Tcl sandbox\nliteral command"];
     link [label="Indexer\nport linking"];
     lex [label="Lexical index\nname matching"];
     vhdl [label="VHDL frontend\nvhdl_lang analysis"];
     sem [label="Verilog frontend\nslang elaboration"];
     exact [label="exact", fillcolor="#e8f5ee", color="#1d8a4e"];
     resolved [label="resolved", fillcolor="#e8f5ee", color="#1d8a4e"];
     heuristic [label="heuristic", fillcolor="#fdf0dc", color="#b26a00"];
     unresolved [label="unresolved\n+ reason", fillcolor="#f8fafb", color="#8d97a1", style="rounded,dashed,filled"];
     tcl -> link [label="port / clock name"];
     link -> resolved [label="one port of the\ntop-level entity"];
     link -> heuristic [label="one port anywhere"];
     link -> unresolved [label="none or several"];
     lex -> heuristic [label="one declaration"];
     lex -> unresolved [label="none or several"];
     vhdl -> resolved [label="name resolved\nby VHDL rules"];
     vhdl -> unresolved [label="vendor library,\nunknown name"];
     sem -> resolved [label="elaborated"];
     sem -> unresolved [label="module not\nin the design"];
     {rank=same; exact; resolved; heuristic; unresolved}
   }

Coverage
--------

Every indexing run produces a coverage report with one entry per input file:

``indexed``
   Fully processed.
``partial``
   Processed, but some constructs were not understood (the reason says
   which).
``skipped``
   Deliberately not processed, with the reason (for example
   "not implemented" while a frontend is still a stub).
``failed``
   Processing was attempted and failed, with the error.

A file that is missing from the coverage report is a bug. The web UI
shows the coverage report as *Index completeness*: to an evaluator,
"coverage" means test coverage (ATE_COV).

The *Index completeness* page splits ``partial`` in three, because they mean
different things to an evaluator:

*lexical only*
   The lexical index reports every HDL, C/C++ and generic Tcl file as
   ``partial`` by design: declarations by pattern, references by name,
   every link heuristic. Expected, and explained once above the table.
*build files*
   Makefiles whose Verilog file lists were read as text (never run) without
   gaps; each list is compiled as one build (ADR-0016). Also by design.
*incomplete*
   Any other ``partial`` file: something in it was not understood, for
   example SDC commands the Tcl sandbox did not execute, or a Makefile word
   with a make function that was not evaluated. These are the real
   gaps of the index and are listed first, after ``failed`` files.

The JSON API keeps the four statuses above.

Provenance and commits
----------------------

Every symbol and reference records the frontend and frontend version that
produced it and the git commit it was derived from. Every page and query
applies to named commits: the version shown in the browser, or, for search
and the coverage overview, the ``latest`` version of every project.

Current status
--------------

What produces which links today:

* **SDC, QSF, QIP, ``_hw.tcl``**: executed in the Tcl sandbox (ADR-0006).
  Constraints become references to ports (``resolved``, ``heuristic`` or
  ``unresolved``), and ``create_clock`` declares clocks.
* **VHDL** (ADR-0013): analysed with ``vhdl_lang`` together with the
  IEEE 1076-2008 libraries ``std`` and ``ieee``. Names are resolved by
  VHDL scoping and visibility (``resolved``); a use is a *drive*
  (assignment target, actual of an ``out`` port), a *read*, or a *port
  connection* (``inout`` or positional), with port and instance named.
  A component instance links to the entity of its name (default binding).
  Vendor libraries such as ``altera_mf`` and the Synopsys packages
  (``std_logic_unsigned``) are not available, so their names are
  ``unresolved`` with the analyser's message, and a file with analysis
  errors is ``partial``. Files a Quartus project lists are analysed per
  project, in the libraries its QSF names (``-library``); other files in
  library ``work``.
* **Verilog and SystemVerilog** (ADR-0003): compiled and elaborated by
  slang, each Quartus project on its own with the files, include paths
  and macros of its QSF (ADR-0014); files no QSF lists together, split
  per board directory when they define the same module more than once. Names are ``resolved``; a use is a *drive* (assignment target,
  actual of an ``output`` port), a *read*, or a *port connection*
  (``inout``), with port and instance named. ``include`` files are found
  in any directory of the commit. An instance of a module that is not in
  the repository (vendor IP, a Platform Designer system whose HDL Quartus
  generates) is ``unresolved`` and linked by name where possible: to a
  VHDL entity or a Platform Designer system, ``heuristic``. Without the
  slang binary the lexical index covers these files.
* **Other Tcl**, and HDL whose semantic frontend is not available: the
  lexical index (ADR-0005), Elixir-style: declarations found by pattern,
  references by name, always ``heuristic`` or ``unresolved`` and the file
  reported as ``partial``.
* **C and C++**: the same lexical index, for HLS sources and Nios II/V
  or HPS software next to the HDL: ``#define`` macros, ``struct``,
  ``union``, ``enum`` and ``class`` names, ``typedef`` and ``using``
  aliases, enumerators and function definitions, without a preprocessor.
  C/C++ names link only to C/C++ declarations, and HDL names only to HDL
  declarations, because software and hardware share names by accident.
  Prototypes are not declarations (a call would otherwise be ambiguous
  between the header and the definition), and member names after ``.``
  and ``->`` are not linked.
* **Platform Designer** (ADR-0011): ``.qsys`` systems (both the
  ``<system>`` format and the IP-XACT design format of newer Quartus Pro
  releases) and the IP-XACT ``.ip`` files of Quartus Pro are read as XML.
  The system, its instances and its exported interfaces are declarations;
  connections and exports link to the instance in the same file
  (``exact``) and to the interface of its component, which a ``_hw.tcl``
  in the repository or another system declares (``heuristic``: Platform
  Designer's IP search paths are not evaluated), or which the ``.ip``
  file named by a Quartus Pro system declares (``resolved``). ``_hw.tcl`` interface
  ports link to the port of the component's top-level HDL module
  (``resolved`` when that module lies next to the ``_hw.tcl``). In the
  HDL, the instantiation of a system and its generated ports
  (``<export>_<signal>``) link to the system and its exports
  (``heuristic``), and so do other mentions of a system or component
  name, for example in the ``qsys-script`` that generates a system. Quartus library IP is not in the repository and stays
  ``unresolved``, with the reason.
* **Semantic HDL frontends** (elaboration, drivers and loads) are not
  implemented yet.
