.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Maintainer entry profile
========================

This profile follows the structure of the Linux kernel's maintainer
entry profiles. It tells contributors what the lutshark-index
maintainers expect beyond the general process documents, and what they
can expect in return. It applies to all subsystems listed in
``MAINTAINERS``.

Overview
--------

lutshark-index is a single repository with one Rust workspace, developed
on GitHub at https://github.com/FPGArtktic/lutshark-index. Changes arrive
as pull requests against ``main``; there are no separate subsystem trees
and no mailing list. Discussion happens in issues and pull requests
(the ``L:`` entry in ``MAINTAINERS``).

The project is in early development (pre-1.0). Interfaces between crates
may still change, but the audit invariants in :doc:`coding-style` and
the security boundary (Tcl sandbox, authentication) are not negotiable
at any stage.

Submit checklist addendum
-------------------------

In addition to :doc:`submitting-patches`, check before you open a pull
request:

- ``scripts/checkpatch.sh`` passes locally, including ``deny`` and
  ``docs``.
- ``scripts/check-commit-msg.sh origin/main..HEAD`` passes.
- Every section of the pull request template is filled in, including the
  audit invariant check boxes.
- Every commit carries ``Signed-off-by:``; the CLA is signed
  (:doc:`cla`).
- User-visible changes are documented in the same series; architecture
  changes have an ADR in ``docs/adr/``.
- Changes to the Tcl sandbox allow-list, auth defaults, the RBAC mapping,
  session or cookie security attributes, lints, CI checks or
  ``deny.toml`` are stated explicitly in the pull request description.
  They need maintainer approval and, where :doc:`licensing` or the ADR
  process requires it, an ADR.
- No new network access and no new external process at index or serve
  time.
- New HDL fixtures are small and licence-compatible.

Key cycle dates
---------------

There are no fixed release cycles or merge windows yet. Development is
continuous: a pull request is merged when it is ready, at any time.
When a release process exists, it will be described here; until then,
``main`` is the only supported version (see :doc:`security-bugs`).

Coding style addendum
---------------------

None beyond :doc:`coding-style`. ``rustfmt`` and clippy output are not
open to debate in review; if a lint is wrong for a case, an
``#[allow]`` with a comment is the answer.

Review cadence
--------------

Maintainers aim to give a first response to a pull request within a
week. Larger series, and changes to ``lutshark-tcl`` or
``lutshark-auth``, which need two approvals (:doc:`review`), may take
longer.

If a pull request has had no response for two weeks, ask politely in
the pull request. Do not open a duplicate pull request.

A pull request is only reviewed in depth once CI is green. Fix failing
checks first; a red CI run is usually the first review comment anyway.
Pull requests that have waited for the submitter's response for a long
time without activity may be closed; they can be reopened at any time.
