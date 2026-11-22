.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0015: Git submodules from other projects
============================================

:Status: accepted
:Date: 2026-11-22

Context
-------

Quartus projects often keep shared code in a git submodule:
neorv32-setups compiles the neorv32 processor from the submodule
``neorv32`` into library ``neorv32``. A submodule is a pointer in the
tree (a path and the commit of another repository); its files are not in
the repository. The index therefore missed them: the QSF file lists
pointed to files that did not exist, every ``library neorv32`` was
unresolved, and the walk did not even report the submodule, because its
path has no known file extension.

lutshark has no network at index or serve time, so it cannot fetch the
submodule. The other repository may, however, be a project in the same
repositories directory.

Decision
--------

* The tree walk reports every submodule (path and commit), whatever its
  name.
* When a project in the repositories directory has the submodule's
  commit, that commit's tree is mounted read-only at the submodule's
  path: its files are indexed as part of the commit (so QSF file lists,
  VHDL libraries and Verilog includes that point into it resolve), and
  the file, directory, raw and diff pages read through the mount; a
  directory inside a mount says which project and commit its files come
  from. Submodules inside a mounted tree are followed up to three levels.
* The match is by commit id only. The commit id identifies the content;
  the URL in ``.gitmodules`` is repository content (hostile input) and
  only appears in messages. Nothing is fetched.
* A submodule no project has is reported: in the index completeness
  (``skipped``, with its URL and commit) and on its page, instead of an
  unexplained "not found".
* QSF paths that differ from the repository only in letter case (written
  on Windows, ``NEORV32/rtl`` for ``neorv32/rtl``) are matched when
  exactly one path fits.

Consequences
------------

* Adding the submodule's repository to the repositories directory is
  enough; it does not even need to be checked out at the right commit,
  only to contain it.
* A commit indexed before its submodule's repository was added keeps its
  index until it is indexed again (a new build of lutshark, or the
  next version); the index completeness says what was missing.
* The submodule's files are indexed once per project that mounts them;
  the version comparison shows a changed submodule as the changed
  pointer, not as changed files.
