.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Review process
==============

Every change to lutshark-index is reviewed before it is merged,
including changes by maintainers. This document describes who reviews,
how many approvals are needed, what reviewers check and what the review
tags mean.

Assignment
----------

Reviewers are assigned from ``MAINTAINERS`` (see :doc:`maintainers`).
For each file changed by the pull request, the entries whose ``F:``
patterns match it name the maintainers (``M:``) and reviewers (``R:``)
of the affected subsystem. All of them are asked for review.

Contributors do not need to pick reviewers themselves, but may point out
in the pull request which subsystems are affected.

Approvals required
------------------

- A change needs an approving review from **at least one maintainer of
  every affected subsystem**.
- Changes to ``crates/lutshark-tcl/`` (the Tcl sandbox) and
  ``crates/lutshark-auth/`` (authentication) need **two** approving
  reviews. These crates are the security boundary of the tool.
- All CI jobs must pass.
- External contributors must have signed the CLA (:doc:`cla`).

A maintainer merges once these conditions are met and no reviewer has an
open objection.

Rules for submitters
--------------------

- Answer every review comment, either with a change or with a reasoned
  reply. Silence is not an answer.
- Do not resolve a thread that a reviewer opened. The reviewer resolves
  it when satisfied.
- Address feedback with additional commits during review, so reviewers
  can see what changed. Squash them into the logical commits before the
  merge (:doc:`submitting-patches`).
- If you disagree, explain why with technical arguments. If the
  disagreement persists, the maintainer of the subsystem decides.

Rules for reviewers
-------------------

- Review the change, not the person. Be specific: point to the line,
  state the problem and, where possible, a way to fix it.
- Distinguish blocking problems from suggestions. Mark optional comments
  as such ("nit:", "optional:").
- Resolve your own threads when your concern is addressed.
- If you cannot review in reasonable time, say so in the pull request so
  that someone else can take over.

What reviewers check
--------------------

Audit invariants
   Every new or changed reference carries a confidence level and nothing
   heuristic is presented as exact; every input file still appears in
   the coverage report; repository content is executed only inside the
   Tcl sandbox; no new network access or external process; provenance is
   recorded (:doc:`coding-style`).

Security
   Input from indexed repositories and from HTTP requests is treated as
   hostile. HTML output is escaped. Permission checks use ``Permission``
   values. Nothing sensitive is logged. Changes to auth defaults, the
   RBAC mapping, session or cookie attributes, or the sandbox allow-list
   are called out explicitly in the pull request.

Correctness and tests
   New behaviour is tested; bug fixes have a regression test that fails
   without the fix; tests do not depend on the network.

Structure
   One logical change per commit; every commit builds; the dependency
   direction between crates is respected; no ``unsafe``
   (:doc:`rust-unsafe-policy`).

Documentation
   User-visible changes are documented in the same series; architecture
   changes have an ADR; public items and modules have doc comments.

Commit messages
   Subject format, a body that explains why, correct trailers
   (:doc:`submitting-patches`).

Licensing
   Every commit is signed off; new dependencies are justified and within
   the licence allow-list; copied code states origin and licence; every
   new file has an SPDX header (:doc:`licensing`).

Review tags
-----------

The tags follow the Linux kernel conventions. They are given in a pull
request comment and recorded as trailers in the commit messages before
the merge.

``Reviewed-by: Name <email>``
   The reviewer has reviewed the change in full, considers it
   technically sound and ready to merge, and is willing to defend that
   opinion. It does not mean the reviewer has tested it.

``Acked-by: Name <email>``
   The person, usually a maintainer of a subsystem the change touches
   only marginally, agrees with the change without having reviewed it in
   full.

``Tested-by: Name <email>``
   The person has tested the change and it worked. Say in the comment
   what was tested and on which input.

``Reported-by: Name <email>``
   Credits the reporter of the problem a fix addresses.

A tag is only added on the explicit statement of the person named. A
tag given for one version of a change does not carry over to a version
that changed substantially; ask again.
