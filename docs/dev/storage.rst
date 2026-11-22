.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Storage
=======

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
Migrations run with foreign keys off, as SQLite's procedure for
rebuilding a table requires, and each is committed only if
``PRAGMA foreign_key_check`` reports nothing; foreign keys are switched on
again afterwards. Released migration files are never edited; a change is
a new file. A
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

Review data
-----------

``ReviewStore`` (``crates/lutshark-store/src/review.rs``) keeps the review
comments (:doc:`/user/comments`, ADR-0008) in the same database. A
``review_thread`` row is the anchor: project, commit, path, line range and
the text of those lines. Everything done to a thread is a
``review_event`` row: ``comment``, ``edit`` and ``delete`` (naming the
comment, which is the id of the event that posted it), ``resolve``,
``reopen`` and ``classify`` (a finding's verdict, components and, when
written, the evaluator's rationale as JSON in ``data``, schema version 3,
ADR-0009; events written before rationales existed read as having none). The state a reader sees (current
texts, deleted comments, resolved or open, the current finding) is derived
from the events in id order by ``Thread::comments``,
``Thread::resolution`` and ``Thread::finding``.

* Rows are never changed or deleted. Triggers refuse ``UPDATE`` and
  ``DELETE`` on both tables, so even a bug, or someone with the database
  file and the ``sqlite3`` shell who does not first drop the triggers,
  cannot rewrite the history silently.
* ``check_anchor`` and ``check_action`` are applied by both stores before
  writing (no empty or oversized texts, edits and deletions only of live
  comments of the same thread, no double resolve). ``append`` checks and
  inserts in one transaction on the single writer connection.
* Review data refers to commits by id only, without a foreign key to
  ``snapshot``: forgetting and re-indexing a commit leaves it alone.
* Who may do what (authors edit their own comments) is checked by the web
  layer, which knows the principal; the store records ``actor`` as given
  (``NULL`` for the anonymous principal of auth mode ``none``).

The conformance suite ``conformance_review.rs`` runs against both stores.

.. literalinclude:: ../../crates/lutshark-store/src/sqlite/0002_review.sql
   :language: sql
   :lines: 16-

Migration 0003 rebuilds ``review_event`` for the ``classify`` action (a
``CHECK`` constraint cannot be altered in SQLite):

.. literalinclude:: ../../crates/lutshark-store/src/sqlite/0003_findings.sql
   :language: sql
   :lines: 17-
