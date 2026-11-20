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

Implementations
---------------

``MemoryStore``
   Keeps everything in memory behind a ``RwLock``. Used today and in tests.
   Contents are lost on restart.

SQLite (planned)
   Same trait, one database file, opened read-only by the web server and
   read-write only by the indexer.

Planned SQLite schema
---------------------

The schema mirrors the model types one to one. Enumerations are stored as
the same lowercase strings used in JSON, so a dump of the database can be
read without the Rust code.

.. code-block:: sql

   CREATE TABLE snapshot (
       commit_id    TEXT PRIMARY KEY,           -- 40 or 64 lowercase hex
       indexed_at   TEXT NOT NULL               -- RFC 3339, UTC
   );

   CREATE TABLE frontend_run (
       id           INTEGER PRIMARY KEY,
       commit_id    TEXT NOT NULL REFERENCES snapshot(commit_id),
       frontend     TEXT NOT NULL,
       version      TEXT NOT NULL,
       UNIQUE (commit_id, frontend)
   );

   CREATE TABLE file (
       id           INTEGER PRIMARY KEY,
       run_id       INTEGER NOT NULL REFERENCES frontend_run(id) ON DELETE CASCADE,
       path         TEXT NOT NULL,
       language     TEXT,
       status       TEXT NOT NULL CHECK (status IN
                        ('indexed', 'partial', 'skipped', 'failed')),
       reason       TEXT,
       CHECK ((status = 'indexed') = (reason IS NULL)),
       UNIQUE (run_id, path)
   );

   CREATE TABLE symbol (
       id           INTEGER PRIMARY KEY,
       run_id       INTEGER NOT NULL REFERENCES frontend_run(id) ON DELETE CASCADE,
       symbol_id    TEXT NOT NULL,
       name         TEXT NOT NULL,
       kind         TEXT NOT NULL,
       language     TEXT NOT NULL,
       path         TEXT NOT NULL,
       line         INTEGER NOT NULL CHECK (line >= 1),
       col          INTEGER NOT NULL CHECK (col >= 1),
       end_line     INTEGER,
       end_col      INTEGER,
       parent_id    TEXT,
       UNIQUE (run_id, symbol_id)
   );
   CREATE INDEX symbol_name ON symbol (name COLLATE NOCASE);

   CREATE TABLE reference (
       id           INTEGER PRIMARY KEY,
       run_id       INTEGER NOT NULL REFERENCES frontend_run(id) ON DELETE CASCADE,
       kind         TEXT NOT NULL,
       path         TEXT NOT NULL,
       line         INTEGER NOT NULL CHECK (line >= 1),
       col          INTEGER NOT NULL CHECK (col >= 1),
       end_line     INTEGER,
       end_col      INTEGER,
       target_id    TEXT,                       -- NULL if unresolved
       target_name  TEXT,                       -- set if unresolved
       confidence   TEXT NOT NULL CHECK (confidence IN
                        ('exact', 'resolved', 'heuristic', 'unresolved')),
       detail       TEXT,
       CHECK ((target_id IS NULL) = (confidence = 'unresolved')),
       CHECK ((target_id IS NULL) = (target_name IS NOT NULL))
   );
   CREATE INDEX reference_target ON reference (target_id);

Provenance is not repeated per row: every symbol, reference and file row
belongs to exactly one ``frontend_run``, which records the frontend, its
version and the commit. The ``CHECK`` constraints enforce the same
invariants as ``FrontendOutput::check_consistency`` at the database level.
