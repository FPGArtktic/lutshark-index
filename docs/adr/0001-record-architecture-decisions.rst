.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0001: Record architecture decisions
=======================================

:Status: accepted
:Date: 2026-11-20

Context
-------

lutshark-index is used for security audits. Auditors, maintainers and
contributors need to know why the tool works the way it does, especially
where a decision affects how far its results can be trusted.

Decision
--------

Architecture decisions are recorded in ``docs/adr/NNNN-title.rst``, one
decision per file, with the sections Context, Decision, Consequences and,
where useful, Alternatives. Status is ``proposed``, ``accepted`` or
``superseded`` (with a reference to the superseding ADR). Accepted ADRs are
not rewritten; a change of mind is a new ADR.

An ADR is required for changes to the architecture, the frontend boundary,
the Tcl sandbox, authentication, the index data model, lifting the
``unsafe`` ban, and any exception to the dependency licence policy.

Consequences
------------

Decisions are reviewable in pull requests like code, and the history of a
decision stays with the source it explains.
