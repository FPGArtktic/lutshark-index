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
     sem [label="Semantic frontends\n(planned)", style="rounded,dashed,filled", fillcolor="#f8fafb", color="#8d97a1", fontcolor="#66707a"];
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
     sem -> exact [style=dashed];
     sem -> resolved [style=dashed];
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

The *Index completeness* page splits ``partial`` in two, because they mean different
things to an evaluator:

*lexical only*
   The lexical index reports every HDL, C/C++ and generic Tcl file as
   ``partial`` by design: declarations by pattern, references by name,
   every link heuristic. Expected, and explained once above the table.
*incomplete*
   Any other ``partial`` file: something in it was not understood, for
   example SDC commands the Tcl sandbox did not execute. These are the real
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
* **Verilog, SystemVerilog, VHDL and other Tcl**: the lexical index
  (ADR-0005), Elixir-style: declarations found by pattern, references by
  name, always ``heuristic`` or ``unresolved`` and the file reported as
  ``partial``.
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
