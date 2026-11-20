.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0007: SQLite through rusqlite for persistent storage
========================================================

:Status: accepted
:Date: 2026-11-20

Context
-------

The index was kept in memory (``MemoryStore``) and rebuilt on every start.
The owner requires a persistent SQL database for the index and, next, for
the review data of evaluation teams (comments, findings, Common Criteria
tags), kept in the data volume so that container upgrades preserve it,
with versioned migrations applied automatically on start.

Requirements: one file in ``/var/lib/lutshark``, no database server and no
network (the container runs with ``--network=none``), concurrent reads
while the indexer writes, transactions, licences compatible with both the
AGPL and the commercial licence, and no ``unsafe`` code in the workspace.

Options considered:

* **rusqlite** with the ``bundled`` feature: thin synchronous binding,
  SQLite compiled into the binary;
* **sqlx** (SQLite driver): asynchronous, compile-time checked queries,
  but a much larger dependency tree and its own runtime integration;
* **an embedded key-value store** (``redb``, ``sled``): pure Rust, but no
  SQL, so the schema and the audit trail planned for review data would be
  reimplemented by hand, and a dump could not be read with standard tools;
* **PostgreSQL**: a server process and network access, against the
  single-container, no-network deployment.

Decision
--------

``lutshark-store`` gains ``SqliteStore``, built on ``rusqlite`` with the
``bundled`` feature.

* The schema is plain SQL in ``crates/lutshark-store/src/sqlite/``, one
  file per migration, applied in order in its own transaction and recorded
  in ``PRAGMA user_version``. Released migrations are never edited, only
  appended. A database with a newer version than the build supports is
  refused and left untouched.
* The database runs in write-ahead-log mode with one writer connection and
  a few read-only connections, so pages are served while a commit is
  indexed. ``put`` replaces one frontend's output for one commit in a
  single transaction.
* Rows keep the columns queries need and the full model value as JSON, so
  that reads return exactly what was stored and both stores pass the same
  conformance test suite.
* The index records the build that produced it (version and git commit of
  the indexer); a commit indexed by another build is indexed again when
  next needed.
* ``[storage] path`` selects the database; without it the in-memory store
  remains (tests, quick local runs).

Consequences
------------

* The binary contains the SQLite C library. The workspace still forbids
  ``unsafe``; the ``unsafe`` code of the binding is in a dependency, as for
  aws-lc-rs. SQLite parses only data the indexer wrote, never repository
  content as SQL, and every statement uses bound parameters.
* Builds need a C compiler (already required by aws-lc-sys).
* ``rusqlite`` and ``libsqlite3-sys`` are MIT, SQLite is public domain;
  ``cargo deny`` passes without exceptions.
* Review data (next requirement) is added as later migrations of the same
  database and follows the same rules; unlike the index it cannot be
  rebuilt, so the upgrading guide asks for a backup of the data volume.
