.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Web interface
=============

The interface is server-rendered and works without JavaScript.

.. figure:: ../_static/screenshots/projects.png
   :alt: Project list with latest commit, tag count and date per project
   :width: 100%

   The project list (day theme).

Layout
------

Top bar
   The lutshark logo (back to the start page), the symbol search box, the
   day/night switch and the signed-in user with a log-out button.

Sidebar
   Only the pages your role may open:

   * **Projects**: every repository of the server, with its latest commit
     and number of tags.
   * **Symbols**: search results for the text in the search box.
   * **Coverage** (``auditor`` and ``admin``): per-file status of the
     indexed commit with counts and reasons.
   * **About**: version, commit and the link to the source code of the
     running build.

Footer
   Every page links to the exact source code of the running version, as the
   AGPL requires.

Browsing source code
--------------------

Open a project to browse its files, like in Bootlin Elixir. The URL names
the project, the version and the path, for example
``/p/neorv32-setups/latest/source/quartus/de0-nano-test-setup/create_project.tcl``,
so links can be shared. The version selector switches between ``latest``
(the current commit of the default branch) and every tag while staying on
the same file. Line numbers are links: ``#L42`` jumps to and highlights
line 42. Files are always shown as plain text; binary files are not shown.

.. figure:: ../_static/screenshots/source-tree.png
   :alt: Directory listing with breadcrumbs, version selector and file sizes
   :width: 100%

   A directory of a project (night theme), with the version selector.

.. figure:: ../_static/screenshots/source-file.png
   :alt: SDC file shown with line numbers
   :width: 100%

   A file with linkable line numbers.

Every identifier in a file is a link. Its page lists where the name is
declared and every file and line that mentions it, in the version you are
looking at; switching the version keeps you on the same identifier. Line
numbers in the reference list are coloured by confidence: solid for
``heuristic`` (exactly one declaration fits), dashed for ``unresolved``
(none or several fit; hover for the reason), highlighted for
instantiations. These links come from a lexical index (ADR-0005): they are
leads, not proofs. Constraints from SDC/QSF files come from the Tcl
sandbox instead (see below) and can be ``resolved``.

SDC, QSF, QIP and ``_hw.tcl`` files are executed in the Tcl sandbox
(ADR-0002, ADR-0006). Their *Evaluated (Tcl sandbox)* tab shows, under
every source line that did something, the Quartus commands exactly as
Quartus would see them: variables substituted (``$clk_period`` becomes
``16.000``), ``foreach``/``for`` loops unrolled into one command per port,
calls from procs marked with their call site, unknown commands (never
executed) and Tcl errors. Every port, pin or net those commands name
becomes a *constraint* reference on the identifier page:

* ``resolved`` (green) when the QSF names the top-level entity
  (``TOP_LEVEL_ENTITY``) and exactly one of its ports has that name;
* ``heuristic`` when no top-level entity is known but exactly one port in
  the whole version has that name;
* ``unresolved`` otherwise (several matches, wildcards such as
  ``key[*]``/``*sync*``, or hierarchical paths); the reason is shown when
  hovering the line number.

Code is coloured by syntax for Verilog/SystemVerilog, VHDL and Tcl-based
files (SDC, QSF, QIP, ``_hw.tcl``).

Comparing versions
------------------

*Compare* (next to the version selector) opens a comparison of two
versions: any ``latest``, branch, tag or commit on either side, chosen from
the same kind of panel; the arrow button swaps them. Above the files it
shows the commits in between with title, author and date (each opens a
comparison of that single commit); when the two versions are exactly one
commit apart, it shows that commit's full message, author, e-mail, date
and parent instead. The page lists every
added, deleted and modified file with the number of added and removed
lines. Opening a file shows a graphical diff, side by side or unified,
with syntax colouring, clickable identifiers and line numbers that link to
the file in that version; it lists only the commits of the range that
changed this file, and its version panels offer only such commits. Unchanged stretches are folded; *Whole file*
shows everything. Binary and very large files are reported but not
compared line by line.

Markdown
--------

Markdown is rendered like on GitHub: a directory's ``README.md`` appears
below its file list, and ``.md`` files open rendered with a
*Rendered / Source* switch. Because repositories are untrusted, raw HTML in
Markdown is shown as text, only ``http(s)``, ``mailto`` and relative links
are kept (relative links open in the source browser of the same version),
and images are never loaded: they become links to the image file. Viewing
a README therefore never contacts another server.

The version selector lists ``latest``, local and remote branches, tags and
the most recent commits; any commit can also be opened by its full id in
the URL and is indexed when first needed.

Auditors also get a *Coverage of this version* link that lists what the
indexer did with every file of that commit.

.. figure:: ../_static/screenshots/coverage.png
   :alt: Coverage report with counts per status and a reason per file
   :width: 100%

   Coverage of a commit: every file with its status and reason. While the
   frontends are stubs, HDL files are reported as skipped.

Searching
---------

Type part of a name in the search box and press Enter. Matching is
case-insensitive and finds the text anywhere in the name. Each result shows
the name, its location as ``file:line:column``, its kind and its language.

Day and night themes
--------------------

The sun/moon button in the top bar switches between the day and night
themes. The choice is stored in a cookie (``lutshark_theme``) for one year.
Without a choice, the interface follows the operating system setting.

Signing in
----------

When the server runs with ``auth.mode = "local"``, you sign in with a user
name and password. After several failed attempts for the same user name or
from the same address, further attempts are refused for a while (the page
says how long); the lockout grows with repeated failures. Sessions end after
the configured lifetime or when you log out.
