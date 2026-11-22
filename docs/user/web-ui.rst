.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Web interface
=============

The interface is rendered on the server and works without JavaScript.
Every page has a stable URL, so links to a line of a file in a given
version can be shared in review notes. For step-by-step audit questions,
see :doc:`use-cases`.

.. figure:: ../_static/screenshots/projects.png
   :alt: Project list with latest commit, tag count, date and the files
         per language of each project
   :width: 100%

   The project list: every git repository in the repositories directory.

Layout
------

Top bar
   The lutshark logo (back to the start page), the symbol search box, the
   day/night switch and the signed-in user with a log-out button.

Sidebar
   Only the pages your role may open:

   * **Projects**: every repository of the server, with its latest commit,
     number of tags and date, and its files per language in the latest
     version (``verilog 12``, ``sdc 2``, ...), which tells what the index
     can say about it: Tcl-based files are evaluated in the sandbox, HDL
     and C/C++ files get heuristic links only.
   * **Symbols**: search results for the text in the search box, across
     the latest version of every project.
   * **Index completeness** (``auditor`` and ``admin``): files per status for the
     latest version of every project, and per-file reports.
   * **About**: version, commit and the link to the source code of the
     running build, what the confidence levels mean, and the frontends
     with their versions.

Footer
   Every page links to the exact source code of the running lutshark build
   (*Source code of this tool build*), as the AGPL requires; it is not the
   indexed project's source.

URLs
   ``/p/<project>/<version>/source/<path>`` for files and directories,
   ``/p/<project>/<version>/ident/<name>`` for identifiers,
   ``/p/<project>/compare?from=&to=`` for comparisons. ``<version>`` is
   ``latest``, a branch, a tag or a full commit id. ``#L42`` jumps to
   line 42.

Browsing source code
--------------------

Open a project to browse its files, like in Bootlin Elixir. A directory's
``README.md`` is rendered below its file list.

.. figure:: ../_static/screenshots/source-tree.png
   :alt: Directory listing of demo-blinky with language and size badges
   :width: 100%

   A directory: the version selector and *Compare* at the top right; next
   to the commit, the pages about this version (*Index completeness*,
   comments, report) for the roles that may see them.

Files are shown with line numbers and syntax colouring for
Verilog/SystemVerilog, VHDL, the Tcl-based Quartus files (SDC, QSF, QIP,
``_hw.tcl``) and C/C++ (``.c .h .cpp .hpp .cc .cxx``: HLS sources, Nios
II/V and HPS software); other text files are shown plain and binary files
are not shown. Every identifier is a link to its identifier page, and every line
number is a link to that line. Verilog macro uses (`` `CNT_WIDTH ``) link
to the macro's page, and the file named by `` `include `` or ``#include``
links to that file when it lies next to the including file (no include
search paths are known).

.. figure:: ../_static/screenshots/c-source.png
   :alt: C driver source of the neorv32 processor with syntax colouring
   :width: 100%

   C next to the HDL: the UART driver of the neorv32 processor.

.. figure:: ../_static/screenshots/c-ident.png
   :alt: Identifier page of the C function neorv32_uart_setup with its
         definition and the files that call it
   :width: 100%

   A C function: its definition (not the prototype in the header) and
   every file that calls it.

.. figure:: ../_static/screenshots/source-file.png
   :alt: Verilog file with syntax colouring and line numbers
   :width: 100%

   A Verilog file: keywords, numbers, strings, comments and preprocessor
   directives are coloured; identifiers are links.

Versions
~~~~~~~~

The version selector opens a panel with ``latest`` (the commit ``HEAD``
points to), local and remote branches, tags and the most recent commits.
Choosing one keeps you on the same file or directory. Any commit can also
be opened by its full id in the URL; it is indexed when first needed.

.. figure:: ../_static/screenshots/version-panel.png
   :alt: Version panel with latest, branches, tags and recent commits
   :width: 100%

   The version panel of a directory.

In a file, the panel lists the commits that changed that file instead of
the recent commits, so that stepping through the history of a file never
shows identical versions; ``latest``, branches and tags are offered as
well (where the file does not exist in one of them, its page says so).

.. figure:: ../_static/screenshots/compare-file-history.png
   :alt: Version panel of blink_div.v listing the two commits that
         changed it
   :width: 100%

   The history of ``blink_div.v``: two of the three commits changed it.

Identifiers and cross-references
--------------------------------

Clicking an identifier opens its page: where the name is declared and,
grouped by file, every line that refers to it, in the version you are
looking at. Switching the version keeps you on the identifier.

.. figure:: ../_static/screenshots/ident-port.png
   :alt: Identifier page of the port led with resolved QSF and SDC
         references
   :width: 100%

   The port ``led``: declared in ``blinky_top.v``, constrained by twelve
   QSF lines and one SDC line in a ``foreach`` loop, which the sandbox
   evaluated once per iteration (22 references).

References are grouped into sections, in the order an audit asks:
*Constrained by* (QSF/SDC lines), *Instantiated in*, *Driven at*, *Read
at*, *Connected in Platform Designer* and *Other references*; each section
is grouped by file. Mentions found by the lexical index stay under *Other
references*, which says that it does not tell drivers from loads yet.

The reference list has one row per reference: the line, the confidence
level, the kind of relation (constraint, instantiation, port connection,
mention, ...), and the reason or command the tool recorded, with the
frontend and version that produced it. Files with more than twenty
references show the rest folded. The subtitle counts the references per
level, and *What the confidence levels mean* explains them (see
:doc:`concepts`):

* ``= exact`` (filled green): the relation is written literally at that
  line;
* ``✓ resolved`` (green outline): for example a QSF/SDC command executed in
  the Tcl sandbox whose target is a port of the top-level entity;
* ``~ heuristic`` (grey): exactly one declaration of that name fits;
* ``? unresolved`` (amber, dashed): none or several fit; the reason says
  which.

*Compact view* (``?view=compact``) shows one number per line instead, in
the same colours, with the reasons in the tooltip; instantiations have a
blue background.

Clicking a line number opens the file there. The clicked line is
highlighted in blue, and every other line of that file that declares or
uses the identifier is marked with an amber bar: solid for declarations,
light for references. A bar above the file names the identifier, lists
the marked lines as chips and offers *Clear*; a ruler along the right
edge of the window has a tick per marked region and jumps there when
clicked. The line you are at is remembered in the address
(``?mark=led&at=50``): it stays highlighted after scrolling, its chip and
ruler tick turn blue, the bar shows the position (``2 / 4``), and
◀ / ▶ go to the previous and next marked line. Clicking the number of a
marked line makes it the current one.

.. figure:: ../_static/screenshots/marked-lines.png
   :alt: Verilog file with the declaration of led and three assignments
         marked in amber, a bar listing them and ticks on the right edge
   :width: 100%

   ``blinky_top.v`` opened from the page of ``led``.

HDL links come from the semantic frontends where they ran (slang for
Verilog/SystemVerilog, ``vhdl_lang`` for VHDL; ADR-0003, ADR-0013) and are
``resolved``; files they did not take keep the links of the lexical index
(ADR-0005), which are leads, not proofs. Constraint and clock links come
from the Tcl sandbox and can be ``resolved``.

A file shared by several builds (Quartus projects, Makefiles, declared
builds; see :doc:`../admin/repositories`) is compiled in each of them, and
a line can link to different declarations in different builds. Such
references name the builds they come from, so that two resolved links on
one line are not a contradiction:

.. figure:: ../_static/screenshots/ident-builds.png
   :alt: Identifier page of neorv32_imem: line 917 of neorv32_top.vhd
         links to the generic memory in two builds, to the iCE40 memory in
         a declared osflow build, and is unresolved in a Quartus project
         whose file list lacks the memory
   :width: 100%

   ``neorv32_imem`` in neorv32-setups: one instance, three answers, each
   with its builds.

Clocks declared with ``create_clock`` or ``create_generated_clock`` are
identifiers too: the declaration is the line that creates the clock
(named by ``-name``, or by its first target as in Quartus), and the
references are every ``-clock``, ``-master_clock``, ``[get_clocks ...]``
and ``set_clock_groups -group`` that names it.

.. figure:: ../_static/screenshots/ident-clock.png
   :alt: Identifier page of the clock clk_50 (night theme)
   :width: 100%

   The clock ``clk_50`` (night theme).

Searching
~~~~~~~~~

Type part of a name in the search box and press Enter. Matching is
case-insensitive and finds the text anywhere in the name. On a page of a
project (a file or an identifier page) the search covers that project in
the version you are looking at, and the result page offers *Search all
projects*; elsewhere it covers the ``latest`` version of every project,
grouped by project. Declarations include device pins (``PIN_A8``, from
``set_location_assignment``), so a search can start from the board.
Each result shows the name (a link to its identifier page), its
location as ``file:line:column`` (a link to that line, with the name
marked), its kind and its language; files whose path contains the text
are listed under *Files*.

.. figure:: ../_static/screenshots/search.png
   :alt: Search results for clk in demo-blinky with three ports and a
         clock, and the scope line with a link to search all projects
   :width: 100%

   Searching for ``clk`` from inside ``demo-blinky``: the search covers
   that project and version; *Search all projects* widens it.

SDC and QSF files: the Tcl sandbox
----------------------------------

SDC, QSF, QIP and ``_hw.tcl`` files are Tcl programs: their variables,
loops and procedures decide which ports a constraint really applies to.
lutshark-index therefore executes them, in its own sandboxed Tcl
interpreter (ADR-0002, ADR-0006), never with ``tclsh`` or Quartus.

.. graphviz::
   :caption: How a constraint becomes a link to a port.
   :alt: Pipeline from an SDC or QSF file through the sandboxed
         interpreter and the recorded commands to constraint references
         linked to ports.

   digraph sandbox {
     rankdir=LR;
     src [label="blinky.sdc\nblinky.qsf"];
     subgraph cluster_sb {
       label="lutshark-tcl sandbox"; style="rounded,dashed"; color="#8d97a1";
       interp [label="Tcl interpreter\nallow-listed commands only,\nstep/time/size limits"];
       rec [label="Recorded calls\ncommand, arguments,\nfile:line, proc call sites"];
       interp -> rec [label="substitute\ncommands"];
     }
     refs [label="Constraint references\nport names, clocks"];
     link [label="Link to ports of\nTOP_LEVEL_ENTITY"];
     res [label="resolved", fillcolor="#e8f5ee", color="#1d8a4e"];
     heu [label="heuristic", fillcolor="#f8fafb", color="#66707a"];
     unr [label="unresolved\n+ reason", fillcolor="#f8fafb", color="#8d97a1", style="rounded,dashed,filled"];
     src -> interp;
     rec -> refs -> link;
     link -> res [label="one port of\nthe top entity"];
     link -> heu [label="no top entity,\none port anywhere"];
     link -> unr [label="none, several,\nwildcard"];
   }

Only the commands on the allow-list exist in the interpreter. Quartus
commands (``set_location_assignment``, ``create_clock``,
``set_input_delay``, ``get_ports`` ...) are *substitute commands*: they do
nothing but record their arguments and location. Anything else the script
calls is not executed and is reported as unknown.

Tcl-based files have two tabs. *Source* shows the file as written:

.. figure:: ../_static/screenshots/sdc-file.png
   :alt: SDC file with Tcl syntax colouring
   :width: 100%

   ``blinky.sdc`` as written, with a variable and a ``for`` loop.

Platform Designer files (``.qsys``, ``.ip``) have a *System* tab next to
*Source*: the instances with their component type and the ``.ip`` file
that defines them, the memory-mapped connections (which master reaches
which slave at which base address, sorted by master and address), the
other connections and the exports, every row linked to its line and every
name to its identifier page. It reads the file with the same parser as the
index; an IP-XACT ``.ip`` file shows its bus interfaces.

*Evaluated (Tcl sandbox)* shows, under every source line that did
something, the commands exactly as Quartus would see them: variables
substituted (``$clk_period`` becomes ``16.000``), ``foreach``/``for`` loops
unrolled into one command per port, calls from procedures marked with the
call site, unknown commands and Tcl errors.

When a command was not executed (the sandbox does not know it) or a Tcl
error occurred, the view says *Partially evaluated*: it names each unknown
command with its number of calls and first line, links the first error,
and states that the constraints those calls would have set are missing
from the index. *Show only the lines with problems* hides the rest.
Repeated calls of the same unknown command on one line (in a loop) are
shown once, with their count.

.. figure:: ../_static/screenshots/tcl-evaluated.png
   :alt: Evaluated view of blinky.sdc with substituted variables and
         unrolled loops
   :width: 100%

   The same file evaluated: one ``set_output_delay`` per bit of ``led``.

.. figure:: ../_static/screenshots/qsf-evaluated.png
   :alt: Evaluated view of the QSF of the HPS fixture with 313 recorded
         commands
   :width: 100%

   The QSF of the HPS fixture: 313 commands recorded, none unknown, no
   errors.

Every port, pin or net those commands name becomes a *constraint*
reference on the identifier page:

* ``resolved`` when the file's Quartus project names its top-level entity
  (``TOP_LEVEL_ENTITY``) and exactly one of its ports has that name. A
  project is a QSF and its directory: a QSF uses its own top-level entity,
  any other constraint file the project whose directory is the deepest one
  containing it, so several projects in one repository (boards, revisions)
  do not get in each other's way. The reason names the project;
* ``heuristic`` when no top-level entity is known but exactly one port in
  the whole version has that name;
* ``unresolved`` otherwise (several matches, wildcards such as
  ``key[*]``/``*sync*``, or hierarchical paths); the reason is shown in
  the row of the reference.

Comparing versions
------------------

*Compare* (next to the version selector) opens a comparison of two
versions: any ``latest``, branch, tag or commit on either side, chosen from
the same kind of panel; the arrow button swaps them.

.. figure:: ../_static/screenshots/compare.png
   :alt: Comparison of v1.0 and latest with commits and changed files
   :width: 100%

   Comparing ``v1.0`` with ``latest``: two commits, five files.

Above the files the page shows the commits in between with title, author
and date (each opens a comparison of that single commit); when the two
versions are exactly one commit apart, it shows that commit's full
message, author, e-mail, date and parent instead. The page lists every
added, deleted and modified file with the number of added and removed
lines.

Constraint files (``.sdc``, ``.qsf``, ``.qip``, ``_hw.tcl``) are also
compared by what they tell Quartus: both versions are evaluated in the Tcl
sandbox and the expanded commands are compared, regardless of order and
line. The list marks each such file with *constraints +n −m* (or
*constraints unchanged* when only comments or layout changed), and the
summary line adds the totals. A ``?`` and "some only partially evaluated"
mean that one version had calls the sandbox did not execute or that
failed; constraints those calls would have set are not compared.

Opening a file shows a graphical diff with syntax colouring, clickable
identifiers and line numbers that link to the file in that version. It
lists only the commits of the range that changed this file, and its
version panels offer such commits next to ``latest``, branches and tags.
Unchanged stretches are folded;
*Whole file* shows everything. Binary and very large files are reported
but not compared line by line.

For a constraint file, *Constraint changes* above the text diff lists the
commands only in the base version (−) and only in the compared one (+),
as the *Evaluated* view shows them: a changed ``set clk_period 10`` shows
up as the ``create_clock`` lines it changes, a ``foreach`` as the calls it
expands to. Line numbers open the line that issued the command, in that
version. When either version was only partially evaluated the section
says so instead of claiming that nothing changed.

Users who may comment see the ``+`` of the file view on the line numbers
of the compared version (the right-hand side): it opens that line in the
file at that version with the new-comment form, so the comment is
anchored to the compared version.

.. figure:: ../_static/screenshots/diff-split.png
   :alt: Side-by-side diff of blinky_top.v
   :width: 100%

   Side by side.

.. figure:: ../_static/screenshots/diff-unified.png
   :alt: Unified diff of blinky_top.v (night theme)
   :width: 100%

   Unified (night theme).

Markdown
--------

Markdown is rendered like on GitHub: a directory's ``README.md`` appears
below its file list, and ``.md`` files open rendered with a
*Rendered / Source* switch. Tables, task lists, footnotes and GitHub alerts
are supported.

.. figure:: ../_static/screenshots/markdown.png
   :alt: Rendered README of the Quartus test fixtures with a table
   :width: 100%

   The README of the test fixtures, rendered.

Because repositories are untrusted, raw HTML in Markdown is shown as text
(HTML comments are hidden, as on GitHub), and only ``http(s)``, ``mailto``
and relative links are kept (relative links open in the source browser of
the same version). Images of the same repository are shown and link to
their page; images on other servers are never loaded and become links to
their address. Viewing a README therefore never contacts another server.

Images
------

Opening a PNG, JPEG, GIF, WebP, BMP or SVG file shows the picture (on a
checkerboard, so that transparency is visible); SVG files also have a
*Source* tab. Pictures are delivered by
``/p/<project>/<version>/raw/<path>``, which serves images only: the type
is taken from the file content (an HTML file named ``.png`` is refused),
and every answer is sandboxed (``Content-Security-Policy: ... sandbox``),
so a hostile SVG opened directly runs no script. Any other file is
refused with ``415``.

Review comments
---------------

Auditors and admins see the review threads of a file below the lines they
are about, a **+** next to each line number to start one, and
**Security Evaluation Comments** in the toolbar for all threads of the project. See
:doc:`comments`.

Coverage
--------

The *Index completeness* page in the sidebar (``auditor`` and ``admin``) lists the
``latest`` version of every project with the number of files per status;
a project opens its full report. In a project, *Index completeness* next to
the commit line opens the report of the version you are looking at: every file of that
commit with its reason, most urgent first: *failed*, *incomplete* (parts not
understood), *skipped*, *lexical only* and *build files* (both by design,
see :doc:`concepts`) and *indexed*. Each count tile filters the list to its
group; every file links to the file at that commit.

.. figure:: ../_static/screenshots/coverage.png
   :alt: Index completeness overview with totals and one row per project
   :width: 100%

   The index completeness overview: the latest version of every project.

.. figure:: ../_static/screenshots/coverage-report.png
   :alt: Index completeness of demo-blinky with a status and reason per
         file
   :width: 100%

   The report of one version: every file with its status and reason.

Day and night themes
--------------------

The sun/moon button in the top bar switches between the day and night
themes. The choice is stored in a cookie (``lutshark_theme``) for one year.
Without a choice, the interface follows the operating system setting.

.. figure:: ../_static/screenshots/source-file-dark.png
   :alt: The Verilog file of the earlier screenshot in the night theme
   :width: 100%

   The night theme.

.. figure:: ../_static/screenshots/fixture-tree.png
   :alt: Directory of the Quartus fixtures with its rendered README in the
         night theme
   :width: 100%

   A directory with its README in the night theme.

Signing in
----------

When the server runs with ``auth.mode = "local"``, you sign in with a user
name and password. After several failed attempts for the same user name or
from the same address, further attempts are refused for a while (the page
says how long); the lockout grows with repeated failures. Sessions end after
the configured lifetime or when you log out.

.. figure:: ../_static/screenshots/login.png
   :alt: Login form with user and password fields
   :width: 100%

   The login page.

About
-----

The *About* page shows the version and the git commit of the running build
and links to its source code (AGPL section 13); the same data is available
as JSON from ``/api/v1/about``. Below that it explains the four confidence
levels (``/about#confidence``, linked from the legend on every identifier
page) and lists the frontends of the build in the order they are offered
files, each with its version and what it covers; these are the names and
versions shown next to every reference. The user guide is not served by
lutshark itself: the page points to ``docs/user/`` in the source code of
the running version.

.. figure:: ../_static/screenshots/about.png
   :alt: About page with version, commit, source link, the confidence
         levels and the start of the frontend table
   :width: 100%

   About this build.
