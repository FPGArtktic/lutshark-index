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

Limitations
-----------

* The index is kept in memory and rebuilt after a restart.
* Symbol search covers the most recently indexed commit; per-project and
  per-version search will follow with the frontends.
