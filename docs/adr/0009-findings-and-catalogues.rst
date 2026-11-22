.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0009: Findings as classified threads; criteria catalogues as data
=====================================================================

:Status: accepted
:Date: 2026-11-21

Context
-------

Evaluators tag what they found with Common Criteria components (for
example ``ADV_ARC.1``, ``ADV_IMP.1``) and a verdict (pass, fail,
inconclusive, n/a), so that the evaluation report can cite the evidence
per component. The owner's requirements: the component catalogue is data,
not code; CC 3.1 R5 and CC:2022 are shipped; administrators add their own
catalogues (scheme- or lab-specific components); findings keep the
catalogue version they were tagged with. Review data is attributed,
timestamped and never deleted (ADR-0008).

Decision
--------

**A finding is a classified thread** (owner decision 2026-11-21). The
event log of a thread gains the action ``classify`` with a verdict (or
none), a list of component references and an optional rationale (added
2026-11-23 after a GUI review in the role of an evaluator: a verdict needs
its reasons next to it); the latest classification is
the thread's finding, and one with no verdict and no components makes it a
plain thread again. Discussion and finding share one history.

**References are snapshots**: catalogue name, version, component id and
title, as they were at tagging time. Editing or removing a catalogue never
changes a recorded finding.

**Catalogues are TOML files**: key, name, version, source, optional note,
families with components (``["id", "title"]`` or a table with a
description). Built-in files live in ``crates/lutshark-web/catalogues/``;
administrators put more in ``[review] catalogue_dir``. All are validated at
start (unique keys, unique ids); an invalid file stops the server with its
name.

**Built-in content** (owner decision 2026-11-21): component ids, families,
the official titles and short family descriptions written for lutshark,
no text of the standard, whose licence does not clearly allow
redistribution under the AGPL. Administrators who hold the standard can
import full texts as their own catalogue.

**Permissions**: classifying needs ``comment``, seeing findings
``view_comments`` (both ``auditor`` and ``admin``); no new permission and
no change of the role mapping.

**Schema**: migration 0003 rebuilds ``review_event`` to allow the new
action and a JSON ``data`` column. SQLite cannot alter a ``CHECK``
constraint; the rebuild follows SQLite's documented procedure, so
migrations now run with foreign keys off and each is committed only if
``PRAGMA foreign_key_check`` finds nothing.

Alternatives considered
-----------------------

* **Separate finding objects** linked to one or more threads or line
  ranges: more flexible (one finding over several files) but a second
  history and more interface. Can be added later on top of classified
  threads if evaluators need it.
* **Catalogues in the database**, edited in the web UI: needs an editor
  and its own audit trail; files in the data volume are versioned by the
  administrator's usual tools and reviewed like configuration.
* **A separate table for classifications** instead of rebuilding
  ``review_event``: avoids the rebuild but splits the log in two sequences
  whose order would have to be reconstructed from timestamps.

Consequences
------------

* Reports (next requirement) list threads with a finding, grouped by
  component, with the recorded catalogue version.
* The CC:2022 composition families and ALC_TDA in the built-in catalogue
  carry a note until checked against the published standard.
* A future change of the event actions needs another rebuild migration;
  the procedure is now part of ``migrate``.
