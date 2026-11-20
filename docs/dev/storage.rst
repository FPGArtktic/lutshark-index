.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Index storage
=============

The index is stored per git commit. Every query names the commit it refers
to, so an auditor never gets an answer computed from a different revision
than the one shown in the UI.

Interface
---------

``lutshark_store::IndexStore`` is the only way the web server reads or
writes the index:

``put(output)``
   Stores the ``FrontendOutput`` of one frontend for ``output.commit``.
   Output that fails ``FrontendOutput::check_consistency`` is refused.
   Storing again for the same commit and frontend replaces the earlier
   output as a whole.

``commits()`` / ``latest_commit()``
   Indexed commits in the order they were first stored.

``search_symbols(commit, query, limit)``
   Case-insensitive substring search on symbol names.

``symbol(commit, id)``, ``references_to(commit, id)``, ``unresolved(commit)``
   Navigation. Unresolved references are returned, never hidden.

``coverage(commit)``
   The merged coverage report of every frontend.

``frontends(commit)``, ``forget(commit)``
   The frontends (name and version) whose output is stored for a commit,
   and removal of a commit for indexing it again. The indexer uses them to
   re-index commits that another build indexed.

Implementations
---------------

Both implementations answer every query identically; one conformance test
suite (``crates/lutshark-store/src/conformance.rs``) runs against both.

``MemoryStore``
   Keeps everything in memory behind a ``RwLock``. Used in tests and when
   no ``[storage] path`` is configured. Contents are lost on restart.

``SqliteStore``
   One SQLite database file (ADR-0007), in write-ahead-log mode: one writer
   connection, four read-only connections, so that pages are served while
   a commit is indexed. ``put`` replaces the run of one frontend for one
   commit in a single transaction.

Migrations
----------

The schema lives in ``crates/lutshark-store/src/sqlite/NNNN_name.sql``.
Opening the store applies every migration the database has not seen, each
in its own transaction, and records the number in ``PRAGMA user_version``.
Released migration files are never edited; a change is a new file. A
database with a higher version than the build knows is refused with
``StoreError::SchemaTooNew`` and not modified, so running an older image
against a migrated volume fails loudly instead of corrupting it.

Re-indexing after an upgrade
----------------------------

The indexer stores its own run (the coverage of files no frontend took)
under the name ``indexer`` with the version ``<version>+<build commit>``.
When a commit is needed and its stored ``indexer`` run has another version,
the commit is forgotten and indexed again: frontends change between builds
even when their version numbers do not. Builds without a known commit
(``unknown``) cannot tell themselves apart; delete the database file after
changing the code of such a build.

Schema
------

The schema mirrors the model types. Enumerations are stored as the same
lowercase strings used in JSON, so a dump of the database can be read
without the Rust code. Queries filter and sort on the columns. A coverage
row keeps its complete model value in ``json``; a symbol or reference row
keeps in ``json`` only what no column holds (for example ``detail``), and
reads rebuild the value from ``json``, the columns and the run (for the
provenance). The conformance suite checks that this round trip is exact. ``name_key`` and
``target_key`` hold the identifier key (leading ``\`` of VHDL extended
identifiers removed, ASCII lower case) used by ``identifier``;
``name_lower`` holds the Unicode lower case used by ``search_symbols``
(substring match with ``instr``, so ``%`` and ``_`` are plain text).

.. literalinclude:: ../../crates/lutshark-store/src/sqlite/0001_index.sql
   :language: sql
   :lines: 12-

Provenance is not repeated per row: every symbol, reference and file row
belongs to exactly one ``frontend_run``, which records the frontend, its
version and the commit. The ``CHECK`` constraints enforce the same
invariants as ``FrontendOutput::check_consistency`` at the database level.
