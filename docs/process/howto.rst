.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

HOWTO do lutshark-index development
===================================

This is the starting point for anyone who wants to change lutshark-index.
It explains how the development process works and where the detailed
rules are. Read it completely before sending your first pull request.

What the project is, and why the process is strict
--------------------------------------------------

lutshark-index is a source-level cross-referencer for Intel/Altera
Quartus FPGA projects. It indexes a git repository and answers "what
connects to what": top-level ports to SDC/QSF constraints, wires to
drivers and loads, modules and entities to their instantiations, and
navigation through Platform Designer systems.

Its primary use is **code audit for security evaluation**. An auditor
acts on the links the tool shows. A wrong link that looks certain is
worse than a missing one. The process therefore favours correctness and
traceability over speed:

- every change is reviewed against the audit invariants described in
  :doc:`coding-style`;
- every commit builds and passes all checks on its own;
- every commit carries a Developer Certificate of Origin sign-off, and
  every external contributor signs the CLA (:doc:`cla`), because the
  project is dual-licensed (:doc:`licensing`).

The repository content that lutshark-index indexes is hostile input.
Keep that in mind in every change you make.

Where things are
----------------

``crates/``
   The Rust workspace. One crate per subsystem: ``lutshark-model``
   (core types and the ``Frontend`` trait), ``lutshark-hdl-verilog``,
   ``lutshark-hdl-vhdl``, ``lutshark-tcl`` (the Tcl sandbox),
   ``lutshark-lexical`` (the lexical index), ``lutshark-qsys`` (Platform
   Designer files), ``lutshark-pdf`` (PDF typesetting),
   ``lutshark-store``, ``lutshark-auth`` and ``lutshark-web`` (the
   ``lutshark`` binary).

``docs/``
   This documentation (Sphinx, reStructuredText), published on Read the
   Docs. See :doc:`documentation-guide`.

``docs/adr/``
   Architecture decision records.

``scripts/``
   ``checkpatch.sh`` and ``check-commit-msg.sh``, the mandatory checks.

``MAINTAINERS``
   Who is responsible for which files. See :doc:`maintainers`.

Tools you need
--------------

- Rust stable with ``rustfmt`` and ``clippy``; ``rust-toolchain.toml``
  selects it automatically when you use ``rustup``.
- ``cargo-deny`` (``cargo install --locked cargo-deny``).
- Python 3 for the documentation build.
- ``shellcheck`` if you change shell scripts.
- Optionally Podman or Docker for the container image.

Build and run:

.. code-block:: sh

   cargo build --workspace
   cargo run -p lutshark-web -- serve --config config/lutshark.example.toml

The life of a change
--------------------

1. **Discuss first.** Open an issue on
   https://github.com/FPGArtktic/lutshark-index/issues for anything
   larger than a typo or an obvious bug fix. Describe the problem, not
   only the solution. Security vulnerabilities are never reported in
   public issues; follow :doc:`security-bugs`.

2. **Write an ADR when the architecture changes.** Changes to the
   architecture, the frontend boundary, the Tcl sandbox, authentication
   or the index data model need an architecture decision record in
   ``docs/adr/``, normally in the same series as the code
   (:doc:`documentation-guide`).

3. **Prepare the series.** Fork the repository, create a topic branch
   from ``main`` and keep it rebased on ``main``. Split the work into
   logical commits as described in :doc:`submitting-patches`. Keep
   refactoring separate from behaviour changes.

4. **Run the checks.** ``scripts/checkpatch.sh`` and
   ``scripts/check-commit-msg.sh origin/main..HEAD`` must pass locally.
   CI runs the same checks; a failing check blocks the merge.

5. **Open a pull request** against ``main`` and fill in the pull request
   template completely: problem, solution, audit invariants, testing,
   documentation and licensing. Sign the CLA in a pull request comment
   if you have not done so before.

6. **Review.** Reviewers are assigned from ``MAINTAINERS``. Answer every
   comment. See :doc:`review` for the rules and the number of approvals
   required.

7. **Merge.** A maintainer merges once the required approvals are
   present and CI is green. Published history on ``main`` is never
   rewritten.

Working with maintainers and reviewers
--------------------------------------

Maintainers are listed with ``M:`` in ``MAINTAINERS``, reviewers with
``R:``. Their time is limited; help them by:

- sending small, focused series with good commit messages;
- explaining *why* a change is needed, not only what it does;
- answering review comments with a change or a reasoned reply, never by
  silently ignoring them;
- not resending an unchanged series to get attention. If a pull request
  has had no response, ask politely in the pull request.

The expected review cadence is described in
:doc:`maintainer-entry-profile`.

AI-assisted contributions
-------------------------

Changes prepared with the help of an AI assistant are accepted under the
same rules as any other change. The human submitter reviews every line,
signs off and is fully responsible for the change. The assistance is
recorded in a trailer, see :doc:`submitting-patches`.

Conduct
-------

Be precise, technical and respectful. Criticise code, not people.
Maintainers may remove comments or contributions that violate this rule.
