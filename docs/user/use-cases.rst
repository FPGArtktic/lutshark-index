.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Use cases and workflows
=======================

This page shows who uses lutshark-index for what, and walks through the
typical audit questions step by step. The screenshots come from
``demo-blinky``, a small Quartus project of a DE10-Lite board with three
tags, and from the test fixtures in ``tests/fixtures/quartus/``.

Who does what
-------------

.. graphviz::
   :caption: Actors and use cases. A role includes everything of the roles
             to its left; dashed use cases are planned, not yet available.
   :alt: Use case diagram with the actors viewer, auditor, admin and
         operator and the use cases of each.

   digraph usecases {
     rankdir=LR;
     node [fillcolor="#fdf0dc", color="#b26a00"];
     viewer  [label="Viewer"];
     auditor [label="Auditor"];
     admin   [label="Admin"];
     operator [label="Operator\n(shell on the host)"];

     subgraph cluster_ui {
       label="lutshark-index web UI"; style="rounded,dashed"; color="#8d97a1";
       node [shape=ellipse, fillcolor="#e5f0fb", color="#1a73c8"];
       browse  [label="Browse projects,\nversions and files"];
       xref    [label="Follow cross-references\n(identifier pages)"];
       search  [label="Search symbols"];
       compare [label="Compare versions\n(project and file diff)"];
       evald   [label="Read SDC/QSF as\nevaluated (Tcl sandbox)"];
       md      [label="Read Markdown\ndocumentation"];
       cov     [label="Check coverage\nof a version"];
       unres   [label="See unresolved\nreferences and reasons"];
       manage  [label="Manage the index"];
       comment [label="Comment on lines,\nreply, resolve"];
       finding [label="Tag findings with\nCC components, verdict"];
       report  [label="Export report\nMarkdown / PDF"];
       node [style="rounded,dashed", fillcolor="#f8fafb", color="#8d97a1", fontcolor="#66707a"];
     }

     subgraph cluster_host {
       label="Server host"; style="rounded,dashed"; color="#8d97a1";
       node [shape=ellipse, fillcolor="#e8f5ee", color="#1d8a4e"];
       repos [label="Drop git repositories\ninto the repos root"];
       users [label="Manage users,\nTLS and configuration"];
       upgrade [label="Upgrade the container,\nkeep the data volume"];
     }

     viewer -> {browse xref search compare evald md};
     auditor -> {cov unres comment finding report};
     admin -> manage;
     operator -> {repos users upgrade};
     auditor -> viewer [arrowhead=empty, style=dashed, label="includes"];
     admin -> auditor [arrowhead=empty, style=dashed, label="includes"];
   }

Roles are explained in :doc:`../admin/authentication`; without login
(``auth.mode = "none"``) every visitor gets the configured anonymous role.

Which pins and timing constraints apply to a port?
--------------------------------------------------

This is the first question of most FPGA audits: the security of a design
often depends on which pins a signal really leaves on and how it is timed.

.. graphviz::
   :caption: From a port to every QSF/SDC line that constrains it.
   :alt: Flow from a port in the source file to its identifier page, the
         marked QSF lines and the evaluated Tcl view.

   digraph port {
     rankdir=LR;
     a [label="blinky_top.v\noutput led"];
     b [label="Identifier page\nled"];
     c [label="blinky.qsf?mark=led\n12 lines marked"];
     d [label="blinky.sdc\nEvaluated tab"];
     a -> b [label="click the name"];
     b -> c [label="click a line number"];
     b -> d [label="click line 19"];
   }

1. Open the top-level file and click the port name (here ``led``).
2. The identifier page lists the declaration and, grouped by file, every
   line that refers to it, one row per reference with the command and the
   reason. ``resolved`` rows: the Tcl sandbox executed the QSF/SDC command
   and the indexer matched its target to a port of the
   ``TOP_LEVEL_ENTITY``.

   .. figure:: ../_static/screenshots/ident-port.png
      :alt: Identifier page of led with a declaration in blinky_top.v and
            resolved references in blinky.qsf and blinky.sdc
      :width: 100%

      ``led``: twelve pin assignments in the QSF and one output delay in the
      SDC, inside a ``foreach`` loop that the sandbox evaluated once per
      iteration (22 references), all ``resolved``.

3. Click a line number. The file opens at that line (blue) and every other
   line that uses ``led`` is marked with an amber bar; the bar above the
   file lists them and the ruler on the right shows where they are.

   .. figure:: ../_static/screenshots/marked-lines.png
      :alt: Verilog file with the declaration of led and three assignments
            marked in amber, a bar listing lines 13, 50, 51 and 52, and a
            ruler on the right edge
      :width: 100%

      The file opened from the identifier page: the declaration (solid bar)
      and the references (light bar) of ``led``.

4. In an SDC or QSF file, switch to *Evaluated (Tcl sandbox)* to see the
   commands as Quartus sees them: ``$clk_period`` replaced by its value and
   the ``for`` loop unrolled into one ``set_output_delay`` per bit.

   .. figure:: ../_static/screenshots/tcl-evaluated.png
      :alt: Evaluated view of blinky.sdc with variables substituted and
            loops unrolled under each source line
      :width: 100%

      Under each source line, the commands it produced.

Where is a clock defined and who uses it?
-----------------------------------------

Clocks have no HDL declaration: ``create_clock -name clk_50`` declares
one. Its identifier page shows that line as the declaration (kind
``clock``) and every ``-clock``, ``[get_clocks ...]`` and
``set_clock_groups -group`` that names it.

.. figure:: ../_static/screenshots/ident-clock.png
   :alt: Identifier page of clk_50, defined in blinky.sdc line 8, with
         resolved references on lines 13, 14 and 19 (night theme)
   :width: 100%

   ``clk_50`` (night theme). A reference is ``resolved`` only when exactly
   one clock of that name exists in the version.

Where is a module declared and instantiated?
--------------------------------------------

Click a module name anywhere, for example ``blink_div`` in an instance.
The page shows the ``module`` declaration and the instantiation lines,
highlighted in blue in the list. Version switching keeps you on the
identifier, so you can check when an instantiation appeared.

.. figure:: ../_static/screenshots/ident-module.png
   :alt: Identifier page of blink_div with its declaration and the two
         instantiation lines in blinky_top.v
   :width: 100%

   ``blink_div``: one declaration, two instances.

For wires and nets the same page lists the declaration and every line that
mentions the name, including port connections of instances. These links
come from the lexical index (see :doc:`concepts`): they are ``heuristic``
and do not yet tell drivers from loads, and ```include`` directives are not
yet linked to the included file (search for its name instead).

Through Platform Designer down to the HDL port
----------------------------------------------

Which component sits behind an exported signal of a Platform Designer
system, and which HDL port does it end in? The ``nested_qsys`` fixture
exports the conduit ``leds`` of the custom component ``led_ctrl`` from
the system ``top_sys``.

1. Open ``top_sys.qsys``. Instance names, component types, exported
   interfaces and connection end points are links; the version panel,
   comments and marks work as in any other file. The *System* tab shows
   the same file as tables: instances with the component or ``.ip`` file
   that defines them, memory-mapped connections (master, slave, base
   address, sorted by master and address), other connections and exports,
   each row linked to its line.

   .. figure:: ../_static/screenshots/qsys-source.png
      :alt: top_sys.qsys with syntax colouring; the export of
            led_ctrl_0.leds and the instance led_ctrl_0 are marked
      :width: 100%

      Exports and instances of ``top_sys``, the uses of ``led_ctrl_0``
      marked.

2. Click ``leds``. It is declared twice: as the interface of the
   ``led_ctrl`` component in its ``_hw.tcl`` and as the export of
   ``top_sys``. The references lead to the ``add_interface_port`` line of
   the ``_hw.tcl`` (``exact``), to the export in ``top_sys.qsys``
   (``heuristic``: the component is found by name, Platform Designer's
   search paths are not evaluated) and to ``.leds_export`` in the Verilog
   top level that instantiates the generated system module
   (``heuristic``: generated ports are named ``<export>_<signal>``).

   .. figure:: ../_static/screenshots/qsys-ident.png
      :alt: Identifier page of leds with two qsys_interface declarations
            and references from the _hw.tcl, the Verilog top and the
            system
      :width: 100%

      ``leds``: component interface and system export.

3. Click ``coe_leds`` on the ``add_interface_port`` line: it is the port
   of the component's top-level module ``led_ctrl``, linked ``resolved``
   because that module lies next to the ``_hw.tcl``.

   .. figure:: ../_static/screenshots/qsys-port.png
      :alt: Identifier page of coe_leds: a Verilog port referenced from
            led_ctrl_hw.tcl line 60 with a resolved link
      :width: 100%

      The HDL port behind the interface.

Instances of a sub-system (``periph_sub``) link to that system, and in
Quartus Pro projects instances link to the ``.ip`` file the system names
(``resolved``). Quartus library IP such as ``clock_source`` is not in the
repository; its instances stay ``unresolved`` with that reason, so the
unresolved list shows which components were not reviewed with the code.

What changed between two releases?
----------------------------------

.. graphviz::
   :caption: Reviewing a change between two versions.
   :alt: Flow from the version panel to the comparison page, the list of
         changed files, the file diff and the commit details.

   digraph review {
     rankdir=LR;
     v [label="Version panel\npick v1.0"];
     c [label="Compare\nv1.0 → latest"];
     f [label="Changed files\n+22 −2"];
     d [label="File diff\nside by side / unified"];
     k [label="Commit card\nmessage, author, date"];
     i [label="Identifier page\nin either version"];
     v -> c -> f -> d;
     c -> k [label="click a commit"];
     d -> i [label="click a name"];
   }

1. Open the version panel and choose the versions, or press *Compare*.
   Branches, tags and recent commits are offered; in a file the commits
   that changed that file take the place of the recent commits.

   .. figure:: ../_static/screenshots/version-panel.png
      :alt: Version panel open with latest, branches, tags and recent
            commits
      :width: 100%

      The version panel of a directory.

2. The comparison lists the commits in between (title, author, date) and
   every added, deleted or modified file with its line counts; constraint
   files also with the number of Quartus commands added and removed after
   evaluation in the Tcl sandbox.

   .. figure:: ../_static/screenshots/compare.png
      :alt: Comparison of v1.0 and latest with two commits and five
            changed files
      :width: 100%

      ``v1.0`` against ``latest``.

3. Open a file to see the diff with syntax colouring; every identifier
   still links to its identifier page, and line numbers open the file in
   that version.

   .. figure:: ../_static/screenshots/diff-split.png
      :alt: Side-by-side diff of blinky_top.v with added lines in green
      :width: 100%

      Side by side, with only the commits that changed this file.

4. For an SDC or QSF file, read *Constraint changes* first: the clocks,
   pin assignments and timing exceptions that differ, with variables and
   loops expanded, so a one-line edit of a variable is seen with all the
   constraints it changes.

Is the index complete?
----------------------

Before relying on an empty result ("nothing constrains this port"), check
the *Index completeness* of the version: every file is listed with its reason, real
gaps first. *Failed* and *incomplete* files (for example constraint files
with commands the sandbox did not execute) are where the index may miss
something; *lexical only* files are covered as designed, with heuristic
links. A file that was skipped cannot contribute references.

.. figure:: ../_static/screenshots/coverage-report.png
   :alt: Index completeness of demo-blinky with counts per status and a
         reason for each file
   :width: 100%

   Coverage of a version: every file with its status and, where the
   index is not complete, the reason. demo-blinky is fully indexed by the
   Verilog frontend and the Tcl sandbox.

From a comment to the evaluation report
---------------------------------------

The team discusses the code in review comments (:doc:`comments`) and
marks threads as findings with Common Criteria components and a verdict
(:doc:`findings`), then exports them as a report (:doc:`reports`).

.. graphviz::
   :caption: Review data. Nothing is ever deleted; every change is
             attributed and timestamped.
   :alt: Flow from a source line to a comment thread, a finding tagged
         with a Common Criteria component and a report.

   digraph planned {
     rankdir=LR;
     l [label="Line range\nat a commit"];
     t [label="Comment thread\nreplies, resolve", fillcolor="#e5f0fb", color="#1a73c8"];
     f [label="Finding\nCC component + verdict", fillcolor="#e5f0fb", color="#1a73c8"];
     r [label="Report\nMarkdown / PDF", fillcolor="#e5f0fb", color="#1a73c8"];
     l -> t -> f -> r;
   }

Comments are anchored to the project, commit, path, line range and the
text of those lines; on other versions they are shown where the text is
unchanged and listed as *outdated* otherwise. Findings carry Common
Criteria components from a catalogue (CC 3.1 R5, CC:2022, or one added by
an administrator) and a verdict. Reports state the tool version, the commits
and the confidence of every cross-reference they cite.
