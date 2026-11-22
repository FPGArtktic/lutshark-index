.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Repositories to index
=====================

lutshark-index works like Bootlin Elixir: put git repositories into one
directory and each becomes a *project* whose versions can be browsed.

.. code-block:: toml

   [repos]
   root = "/srv/lutshark/repos"
   scan_interval_secs = 60
   max_file_bytes = 4194304
   max_versions = 50

``root``
   Absolute path. Every subdirectory that is a git repository, bare
   (``project.git``) or with a work tree (``project/.git``), becomes a
   project named after the directory (without ``.git``). Names may contain
   letters, digits, ``-``, ``_`` and ``.``.
``scan_interval_secs`` (default 60)
   The directory is scanned at start-up and then at this interval. New
   repositories, tags and commits appear without a restart.
``max_file_bytes`` (default 4 MiB)
   Larger files are neither shown nor indexed (reported as failed in the
   coverage report).
``max_versions`` (default 50)
   ``latest`` and the newest tags that are indexed per project.

Versions
--------

``latest``
   The commit ``HEAD`` points to, shown with its branch name.
Tags
   Every tag that points (directly or through an annotated tag) to a
   commit, newest commit first.

To follow upstream development, keep the repositories updated outside
lutshark (for example ``git fetch --tags`` from a cron job on the host);
the next scan picks the changes up. lutshark itself never fetches anything.

What is read, and how safely
----------------------------

Repositories are treated as hostile input:

* they are read in process with gix in isolated mode: no global or system
  git configuration, no environment, no hooks, no external ``git``, no
  network;
* only git objects and references are read; work trees are ignored, so a
  dirty checkout does not matter;
* the directory can (and in the container is) mounted read-only;
* every path is validated, symbolic links are not followed, submodules
  are listed but not entered, and reads are limited in size, entry count
  and depth.

Coverage
--------

Each indexed commit gets a coverage report covering every file with a known
language (Verilog, SystemVerilog, VHDL, SDC, QSF, QIP, Tcl, ``_hw.tcl``,
``.qsys``, ``.ip``): processed by a frontend, or skipped/failed with a
reason such as ``no frontend for sdc``, ``symbolic link (not followed)`` or
a size limit. Directories that are not repositories, or have unusable
names, are listed under *Not indexed* on the projects page for auditors.

Git submodules
--------------

A git submodule is only a pointer to a commit of another repository; its
files are not in the repository and lutshark never fetches anything. Put
the submodule's repository into the repositories directory as well (a
clone that contains the pinned commit is enough): lutshark then mounts
that commit's files read-only at the submodule's path, indexes them as
part of every commit that points there and lets you browse them under
that path. A submodule whose commit no project has is listed in the
index completeness with its URL and commit. See ADR-0015.

.. figure:: ../_static/screenshots/submodule-mount.png
   :alt: Directory neorv32 of neorv32-setups with the note that its files
         come from project neorv32 at commit b3f390870f77
   :width: 100%

   The submodule ``neorv32`` of neorv32-setups, mounted from the project
   ``neorv32``.

Builds
------

The HDL frontends compile each build of a commit on its own, so that two
boards with their own copy of a module are not mixed up. lutshark learns
the builds from:

* **Quartus projects**: every QSF, with the QIP files it pulls in, read
  in the Tcl sandbox (ADR-0014);
* **Makefiles**: the Verilog file lists of ``Makefile`` and ``*.mk``
  files, read as text and never run. Only plain top-level assignments
  count (``SYN_FILES += rtl/fpga_core.v``); anything that depends on how
  make is invoked is left out. The index completeness lists such a
  Makefile as *partial* and says what was read (ADR-0016);
* **declared builds** in the configuration, for builds that only running
  the build system would reveal, and for VHDL builds that need named
  libraries.

Files that belong to no build are compiled together, split where copies
of a design unit in different board directories would collide.

.. figure:: ../_static/screenshots/coverage-makefile.png
   :alt: Index completeness of verilog-ethernet with 102 build files and
         Makefiles with gaps listed as incomplete
   :width: 100%

   verilog-ethernet: board Makefiles read without gaps are *build files*;
   a Makefile with a word that was not evaluated is *incomplete*, with the
   reason.

Declaring a build
~~~~~~~~~~~~~~~~~

Add one ``[[repos.builds]]`` table per build to the configuration. For
example, one osflow board of neorv32-setups, whose memory files and
library ``neorv32`` are chosen inside make recipes:

.. code-block:: toml

   [[repos.builds]]
   project = "neorv32-setups"            # directory name in [repos] root
   name = "osflow iCEBreaker MinimalBoot"
   top = "neorv32_iCEBreaker_BoardTop_MinimalBoot"

   [[repos.builds.files]]
   library = "neorv32"
   paths = ["neorv32/rtl/core/*.vhd",
            "osflow/devices/ice40/neorv32_*mem.ice40up_spram.vhd"]
   exclude = ["neorv32/rtl/core/neorv32_imem.vhd",
              "neorv32/rtl/core/neorv32_dmem.vhd"]

   [[repos.builds.files]]                # no library: work
   paths = ["osflow/processor_templates/neorv32_ProcessorTop_MinimalBoot.vhd",
            "osflow/board_tops/neorv32_iCEBreaker_BoardTop_MinimalBoot.vhd"]

Patterns are repository paths (also inside mounted submodules) with
``*`` (within one directory level), ``?`` and ``**`` (any number of
levels); ``..`` and absolute paths are refused. Optional keys:
``include_dirs`` (Verilog include directories) and ``defines``
(``"NAME"`` or ``"NAME=VALUE"``). A build applies to every version of the
project; changing it indexes the project again at the next scan or
restart.

Limitations
-----------

* The index is kept in memory and rebuilt after a restart.
* Symbol search covers the most recently indexed commit; per-project and
  per-version search will follow with the frontends.
