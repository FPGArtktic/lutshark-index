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

A file that is missing from the coverage report is a bug.

Provenance and commits
----------------------

Every symbol and reference records the frontend and frontend version that
produced it and the git commit it was derived from. Queries always name a
commit; by default the most recently indexed one.

Current status
--------------

The HDL frontends and the Tcl sandbox are stubs: every Verilog,
SystemVerilog and VHDL file is reported as ``skipped`` with reason
"not implemented". The web UI, API, authentication and storage are in
place.
