.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

The MAINTAINERS file
====================

``MAINTAINERS`` in the repository root records who is responsible for
which part of lutshark-index. It uses the format of the Linux kernel's
``MAINTAINERS`` file. Reviewers are assigned from it (:doc:`review`),
and the copyright holder for commercial licensing (:doc:`licensing`,
:doc:`cla`) is identified by it.

Format
------

The file starts with comment lines (``#``) and a legend. After that,
each subsystem is one entry: a title line in capital letters, followed by
tag lines, followed by an empty line. Each tag line is a single capital
letter, a colon, a tab and the value:

.. code-block:: text

   TCL SANDBOX
   M:	Mateusz Okulanis <FPGArtktic@outlook.com>
   L:	https://github.com/FPGArtktic/lutshark-index/issues
   S:	Maintained
   F:	crates/lutshark-tcl/

The tags are:

``M:``
   Maintainer: ``Name <email>``. Maintainers review and approve changes
   to the subsystem and merge them. An entry may list several.

``R:``
   Designated reviewer: ``Name <email>``. Reviewers are asked for review
   of every change to the subsystem but do not merge.

``L:``
   Where the subsystem is discussed. For lutshark-index this is the
   GitHub issue tracker; there is no mailing list.

``S:``
   Status, one of:

   - ``Supported``: someone is paid to look after it;
   - ``Maintained``: someone actually looks after it;
   - ``Odd Fixes``: it has a maintainer but they have little time;
   - ``Orphan``: no current maintainer;
   - ``Obsolete``: old code, to be removed.

``F:``
   Files and directories belonging to the subsystem, relative to the
   repository root. A trailing ``/`` matches a directory and everything
   below it. Shell wildcards (``*``, ``?``) are allowed; as in the
   kernel, ``*`` also matches ``/``, so ``*.md`` matches Markdown files
   in every directory. An entry may have several ``F:`` lines.

Entries are listed from the core of the system outwards: the model
first, then the frontends, the sandbox, the store, authentication, the
web server, and finally documentation and CI.

The copyright holder named in ``CLA.md`` and ``COMMERCIAL.md`` is the
``M:`` of the ``LUTSHARK MODEL`` entry.

Finding the reviewers for a change
----------------------------------

There is no helper script yet. List the files your series changes:

.. code-block:: sh

   git diff --name-only origin/main...HEAD

then look up every entry whose ``F:`` patterns match one of them. A file
can match several entries (for example a crate's ``README.md`` matches
both its crate entry and ``DOCUMENTATION``); all of them apply. The
``M:`` and ``R:`` people of all matching entries are the reviewers of
the change, and at least one ``M:`` of each matching entry has to
approve it.

The subsystem names in commit subjects (:doc:`submitting-patches`)
correspond to these entries: ``model``, ``hdl-verilog``, ``hdl-vhdl``,
``lexical``, ``qsys``, ``pdf``, ``tcl``, ``git``, ``store``, ``auth`` and ``web`` to the crate entries, ``docs``
to ``DOCUMENTATION``, and ``ci``, ``build`` and ``container`` to
``CI AND BUILD``.

Changing MAINTAINERS
--------------------

Adding yourself as ``R:`` for a subsystem you have been reviewing is
welcome; send a pull request with subject prefix ``docs:``. Becoming an
``M:`` is decided by the existing maintainers. Changes to
``MAINTAINERS`` are reviewed like any other change.
