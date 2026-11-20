.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Rust ``unsafe`` policy
======================

lutshark-index processes hostile input and is used to make security
decisions. Memory safety is a property the project relies on, not an
optimisation target. This document states the rules for ``unsafe`` code.

The rule
--------

``unsafe`` code is forbidden in every crate of the workspace. The
workspace ``Cargo.toml`` sets:

.. code-block:: toml

   [workspace.lints.rust]
   unsafe_code = "forbid"

and every crate inherits the workspace lints with
``[lints] workspace = true``. Because the level is ``forbid`` rather
than ``deny``, it cannot be overridden by ``#[allow(unsafe_code)]`` in
the source. A crate that stops inheriting the workspace lints, or that
overrides ``unsafe_code``, is rejected in review.

There is no "small" or "obviously correct" exception. Performance is not
a reason: find a safe formulation or a reviewed dependency that provides
it.

Lifting the rule
----------------

Allowing ``unsafe`` anywhere in the workspace requires both:

1. an accepted ADR in ``docs/adr/`` that states why no safe alternative
   exists (including existing crates), the exact scope (crate, module,
   functions), the safety invariants and how they are tested; and
2. explicit sign-off by the maintainers (``M:`` in ``MAINTAINERS``) of
   every affected subsystem.

If an exception is granted, the ``unsafe`` code is confined to one small
module, each ``unsafe`` block carries a ``// SAFETY:`` comment that
proves the invariants it relies on, and the lint level is lowered for
that crate only, never for the workspace.

Dependencies
------------

Many dependencies contain ``unsafe`` code (for example the TLS stack and
its cryptographic provider). This is accepted, under these conditions:

- Every new dependency is justified in its commit message, including why
  it is needed and which alternatives were considered
  (:doc:`submitting-patches`). Prefer no new dependency; prefer
  dependencies that are widely used and maintained.
- ``cargo deny check`` runs in CI. Its advisories check fails on known
  RustSec advisories against the dependency tree, which include
  memory-safety bugs in ``unsafe`` code, unless the advisory is listed
  in ``deny.toml`` with a justification. Adding such an exception needs
  maintainer approval.
- ``cargo deny`` also restricts dependency sources to crates.io, so no
  unreviewed git dependency can enter the build.
- Reviewers look at whether a new dependency brings in significant
  ``unsafe`` or native code and whether that is proportionate to what
  it provides.

Code that runs as a separate process (for example a future HDL helper
tool) is not covered by this lint. Such a process is untrusted from the
point of view of lutshark-index: its output is validated like any other
input, and adding one requires maintainer approval.
