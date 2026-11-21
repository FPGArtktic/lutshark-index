.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Submitting patches
==================

This document describes how to prepare a change for lutshark-index so
that it can be reviewed and merged. It follows the Linux kernel's
"Submitting patches" document, adapted to GitHub pull requests. The
mechanical parts are enforced by ``scripts/checkpatch.sh`` and
``scripts/check-commit-msg.sh``; everything else is checked in review.

Separate your changes
---------------------

Each commit contains **one logical change**. A bug fix, a refactoring and
a new feature are three commits, even if they touch the same lines.
Whitespace or formatting changes are never mixed with functional ones.

Every commit must build and pass all checks on its own, not only the
last commit of the series. Reviewers and ``git bisect`` depend on this:
a commit that breaks the build hides every bug introduced near it.

If a change is large, split it into a series that a reviewer can read
commit by commit, for example: preparatory refactoring, new type, first
user of the new type, documentation.

Describe your changes
---------------------

Commit messages have this format:

.. code-block:: text

   <subsystem>: <imperative summary>

   Explain the problem first: what is wrong or missing and who is
   affected. Then explain why this change is the right solution, which
   alternatives were rejected and what the user-visible effects and
   limitations are. Wrap the body at 72 columns.

   Fixes: 1234567890ab ("store: add snapshot lookup by commit")
   Link: https://github.com/FPGArtktic/lutshark-index/issues/42
   Signed-off-by: Jane Doe <jane@example.org>

Subject line
~~~~~~~~~~~~

- ``<subsystem>`` is the crate name without the ``lutshark-`` prefix, or
  one of the non-crate subsystems:

  ================  ==========================================
  Subsystem         Scope
  ================  ==========================================
  ``model``         ``crates/lutshark-model/``
  ``hdl-verilog``   ``crates/lutshark-hdl-verilog/``
  ``hdl-vhdl``      ``crates/lutshark-hdl-vhdl/``
  ``lexical``       ``crates/lutshark-lexical/``
  ``qsys``          ``crates/lutshark-qsys/``
  ``pdf``           ``crates/lutshark-pdf/``
  ``tcl``           ``crates/lutshark-tcl/``
  ``git``           ``crates/lutshark-git/``
  ``store``         ``crates/lutshark-store/``
  ``auth``          ``crates/lutshark-auth/``
  ``web``           ``crates/lutshark-web/``, ``config/``
  ``docs``          ``docs/`` and Markdown files
  ``ci``            ``.github/``, ``scripts/``
  ``build``         Cargo, toolchain, lint and ``deny.toml`` files
  ``container``     ``Containerfile`` and container setup
  ================  ==========================================

- A change that necessarily touches several subsystems lists them
  separated by a comma and a space, for example
  ``auth, web: limit failed logins``. Prefer splitting the change if
  that is possible without breaking a commit.
- The summary is in the imperative mood ("add", "fix", "remove", not
  "added" or "fixes"), at most 72 characters including the prefix, and
  has no trailing period.
- The second line is empty.

Body
~~~~

The body explains **why**. The diff already shows what changed. Include
the information a reviewer or a future auditor needs to judge the change
without reading the issue tracker: the problem, the reasoning, the
effect on confidence levels or coverage reports where relevant, and
known limitations. Wrap at 72 columns; trailers, URLs and indented
quotes such as log output may be longer.

New dependencies
~~~~~~~~~~~~~~~~

A commit that adds a Rust dependency justifies it in the body: what it
is for, which alternatives were considered and why they were rejected,
and its licence (including the licences of new transitive dependencies).
The dependency must pass ``cargo deny check``; the allowed licences are
listed in :doc:`licensing`. Prefer no new dependency.

Code taken from another project is identified in the commit message
together with its origin and licence. Code under GPL, LGPL or AGPL is
not accepted (see :doc:`licensing`).

Trailers
--------

Trailers go at the end of the message, one per line, after an empty
line.

``Signed-off-by: Name <email>``
   Required on every commit. By adding it you certify the Developer
   Certificate of Origin 1.1 (https://developercertificate.org/): you
   wrote the change or otherwise have the right to submit it under the
   project licence. The name and address must match the commit author
   exactly; ``scripts/check-commit-msg.sh`` checks this. Use
   ``git commit -s``. Pseudonymous or anonymous sign-offs are not
   accepted. External contributors must also have signed the CLA
   (:doc:`cla`).

``Fixes: <12-char sha> ("<subject>")``
   Required for bug fixes. Names the commit that introduced the bug,
   with the first 12 characters of its hash and its subject line in
   parentheses and double quotes. The format is checked.

``Link: <url>``
   Points to an issue, discussion or external document that gives
   background.

``Closes: <url>``
   Like ``Link:``, for an issue that this commit resolves.

``Reported-by: Name <email>``
   Credits the person who reported the problem.

``Reviewed-by:``, ``Acked-by:``, ``Tested-by:``
   Given by reviewers and testers, see :doc:`review`. Never add one on
   someone's behalf without their explicit statement in the pull
   request.

``Co-developed-by:``, ``Assisted-by:``, ``Co-Authored-By:``
   Mark contributions of further authors and of AI assistants. A human
   co-developer adds their own ``Signed-off-by:`` as well. An AI
   assistant never signs off: the human submitter reviews every line,
   adds the ``Signed-off-by:`` and is fully responsible for the change.

Documentation and tests in the same series
------------------------------------------

- A user-visible change (configuration, command line, web UI, API,
  container behaviour, indexing results) comes with its documentation
  change in the same series.
- An architecture change comes with an ADR in ``docs/adr/``.
- New behaviour comes with tests; every bug fix comes with a regression
  test that fails without the fix (:doc:`coding-style`).

Mandatory checks
----------------

Before opening or updating a pull request, run:

.. code-block:: sh

   scripts/checkpatch.sh
   scripts/check-commit-msg.sh origin/main..HEAD

``scripts/checkpatch.sh`` runs the checks ``headers`` (SPDX headers),
``fmt``, ``clippy``, ``test``, ``deny`` and ``docs``. Pass check names to
run a subset, for example ``scripts/checkpatch.sh fmt clippy``. A check
whose tool is missing fails; it is never skipped silently.

``scripts/check-commit-msg.sh`` takes one commit, a range
``<base>..<head>`` or ``--all``. It checks the subsystem prefix, the
subject length and trailing period, the empty second line, the 72-column
body, the ``Signed-off-by:`` matching the author and the ``Fixes:``
format.

CI runs the same checks, one job each, plus ``shellcheck`` on
``scripts/*.sh``. A failing job blocks the merge.

The pull request
----------------

- Open the pull request from a topic branch of your fork against
  ``main``. Fill in every section of the template.
- During review, address feedback with additional commits so that
  reviewers can see what changed. Before the merge, squash them into the
  logical commits they belong to. Rewriting your own topic branch for
  this is expected.
- Keep the branch rebased on ``main``; do not merge ``main`` into it.

Never rewrite published history
-------------------------------

History on ``main`` and on any other shared branch is never rewritten,
and shared branches are never force-pushed. A mistake that reached
``main`` is corrected by a new commit, normally a revert or a fix with a
``Fixes:`` trailer.
