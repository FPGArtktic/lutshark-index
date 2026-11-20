.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Coding style
============

This document describes how code in lutshark-index is written. The
formatting and lint rules are enforced mechanically; the design rules
and audit invariants are enforced in review (:doc:`review`).

Formatting
----------

``rustfmt`` output is final. Run ``cargo fmt --all`` before committing;
CI runs ``cargo fmt --all -- --check``. Do not hand-format against
``rustfmt`` and do not add ``#[rustfmt::skip]`` without a comment that
explains why. ``rustfmt.toml`` uses only stable options.

Lints
-----

The workspace lints in ``Cargo.toml`` apply to every crate (each crate
has ``[lints] workspace = true``):

- ``unsafe_code = "forbid"``, see :doc:`rust-unsafe-policy`;
- ``missing_docs = "warn"``;
- clippy ``pedantic`` at ``warn``;
- clippy ``unwrap_used``, ``expect_used`` and ``panic`` at ``warn``.

Clippy runs as ``cargo clippy --workspace --all-targets -- -D warnings``,
so every warning is an error. Every ``#[allow(...)]`` or ``#[expect(...)]``
carries a comment explaining why the lint does not apply. Keep the scope
of an ``allow`` as small as possible: an item, not a module. Changing
the workspace lints or ``clippy.toml`` to weaken a check needs maintainer
approval.

Errors and panics
-----------------

- No ``unwrap()``, ``expect()`` or ``panic!`` outside tests.
  ``clippy.toml`` permits them in tests, where they are the idiomatic way
  to fail.
- Fallible functions return typed errors defined with ``thiserror``.
  Library crates do not return stringly-typed or boxed errors.
- Add context at the boundary where it is known (file, line, command,
  configuration key), not deep inside pure functions.
- Hostile input must never crash the indexer or the server. An input that
  cannot be processed becomes an error or a coverage entry, not a panic.

Documentation in code
---------------------

- Every public item has a doc comment.
- Every module starts with a ``//!`` comment that describes its
  responsibility and its invariants: what the module guarantees and what
  its callers must guarantee.
- Comments explain *why*. Do not restate the code.

Structure
---------

- Prefer small, pure functions. Parsing and I/O are separated: a parser
  takes text or bytes and returns data; reading files and repositories
  happens in a thin layer around it. This keeps parsers testable without
  a file system.
- The dependency direction between workspace crates is strictly
  downward::

     web -> {auth, store, frontends, tcl} -> model

  ``lutshark-model`` depends on no other workspace crate. Frontends never
  depend on each other, on ``lutshark-store`` or on ``lutshark-web``.
- Frontends implement ``lutshark_model::Frontend`` and return
  ``FrontendOutput``. Backend-specific types do not cross the crate
  boundary.
- New dependencies are justified in the commit message
  (:doc:`submitting-patches`) and must pass ``cargo deny check``. Prefer
  no new dependency.

Audit invariants
----------------

These rules exist because auditors act on what the tool shows. Breaking
one of them is a bug, regardless of whether a test notices.

Confidence levels
   Every reference carries a confidence level: ``Exact``, ``Resolved``,
   ``Heuristic`` or ``Unresolved``. The field is never dropped and never
   upgraded without a semantic reason that the code can state. A
   heuristic result is never presented as exact. Unresolved references
   are reported, not hidden.

Coverage
   Every indexing run produces a complete coverage report: each input
   file is indexed, partial, skipped or failed, with a reason. Silently
   skipped input is a bug.

Provenance
   Each symbol and reference records which frontend and version produced
   it and the git commit it refers to.

Hostile input
   Repository content is hostile input. SDC, Tcl, QSF and ``_hw.tcl``
   files are executed only inside the sandboxed interpreter of
   ``lutshark-tcl``. Never call ``tclsh``, ``quartus_*`` or a shell on
   repository content anywhere else. Paths from an indexed repository
   are never trusted to stay inside it.

No network
   No code path fetches anything at index or serve time. The runtime
   container has no network access.

Web output and secrets
----------------------

- All HTML output is escaped. Source code is rendered as text, never as
  HTML.
- Handlers check ``Permission`` values, never role names.
- Never log passwords, password hashes, session tokens or cookie values,
  not even at debug level.

Tests
-----

- Unit tests live next to the code in a ``#[cfg(test)]`` module.
  Integration tests live in the crate's ``tests/`` directory.
- New behaviour comes with tests. Every bug fix comes with a regression
  test that fails without the fix.
- HDL fixtures go in ``tests/fixtures/<language>/``. They are small,
  written for the test or under a licence compatible with the project
  (:doc:`licensing`). Never add proprietary IP cores or vendor-generated
  files.
- Tests must not need network access.

File headers
------------

Every file starts with the SPDX header described in :doc:`licensing`,
for Rust:

.. code-block:: rust

   // SPDX-License-Identifier: AGPL-3.0-only
   // SPDX-FileCopyrightText: 2026 <copyright holder>
