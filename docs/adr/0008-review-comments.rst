.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0008: Review comments as an append-only event log
=====================================================

:Status: accepted
:Date: 2026-11-21

Context
-------

Evaluation teams need comments on the code like comments in a word
processor: threads on a line or line range of a file at a commit, replies,
resolve and reopen, author and time, edits with history. The owner's rules
for review data: every change is attributed and timestamped, nothing is
hard-deleted, and a comment is shown on later versions only where the
commented text still matches, otherwise marked outdated and never moved
silently. The web UI has no JavaScript and a strict CSP. Auth mode
``none`` has no session cookie.

Decision
--------

**Data.** A thread is an anchor (project, commit, path, line range, the
text of those lines at that commit) plus an append-only log of events:
``comment``, ``edit``, ``delete``, ``resolve``, ``reopen``, each with time
and actor. The current state is derived from the log. In SQLite
(migration 0002) triggers refuse ``UPDATE`` and ``DELETE`` on both tables.
Review data references commits by id, not by foreign key, so the index can
be forgotten and rebuilt without touching it. Both stores implement one
``ReviewStore`` trait and pass one conformance suite.

**Permissions** (owner decision 2026-11-21). New permissions
``view_comments`` and ``comment``, both granted to ``auditor`` and
``admin``. Viewers do not see comments, which may describe
vulnerabilities. Only the author of a comment edits or deletes it; anyone
with ``comment`` replies, resolves and reopens. In mode ``none`` writing
requires ``anonymous_role`` ``auditor`` or ``admin``, and the actor is
recorded as ``NULL`` and shown as *anonymous (no login)*.

**Placement on other versions.** A thread written on commit A is shown on
commit B at its lines if lines ``start..end`` of the file at B are exactly
the stored text; otherwise it is listed as outdated below the file. No
fuzzy matching and no moving to another line: a wrong placement would
attach an auditor's statement to code it was not made about.

**Requests.** Plain HTML forms posting to ``/p/{project}/comment`` and
``/review/{thread}/...``, answered with a redirect back to the page and
the thread (``#T<id>``). Forms carry the commit id shown, so a moving
branch cannot change the anchor. Cross-site request forgery is refused
by the browser's ``Sec-Fetch-Site`` header (``same-origin`` or ``none``
accepted), or, when that header is missing, by comparing ``Origin`` with
the host. Requests with neither header do not come from a current browser
and pass on to the permission check. This protects mode ``none``, where
no ``SameSite=Strict`` session cookie exists, without a token store.

Amendment (2026-11-21): browsers send ``Sec-Fetch-Site`` only to secure
origins (HTTPS or localhost), so over plain HTTP to another address only
``Origin`` is checked. The pages used ``Referrer-Policy: no-referrer``,
under which browsers send ``Origin: null`` on form posts, and every form
was refused. Pages now send ``Referrer-Policy: same-origin``: the server
sees the real origin of its own pages, other sites still get neither a
referrer nor an origin. ``Origin: null`` stays refused, because sandboxed
frames of other sites send it too.

Alternatives considered
-----------------------

* **Mutable rows with an audit table**: the current text in place and old
  texts copied to a history table. Two sources of truth, and the history
  is only as complete as the code that writes it. The event log has one.
* **Synchronizer CSRF tokens** in every form: needs per-session state,
  which mode ``none`` does not have, or a signing key to manage. Fetch
  metadata headers are sent by all current browsers and need neither.
* **Re-anchoring by searching the excerpt** in the new version, as some
  code-review tools do: convenient, but may attach a comment to a copy of
  the code elsewhere. It can be added later as an explicit suggestion
  ("the text was found at line N"), never as a silent move.
* **Markdown in comments**: plain text is enough for discussion and needs
  no sanitising; reports may render it later.

Consequences
------------

* The database grows with every edit; comments are small, so this is
  acceptable, and it is exactly the audit trail the rules require.
* A thread disappears from its lines as soon as any of them changes, even
  by whitespace; it is still listed as outdated with its original text and
  a link to its commit.
* Findings with Common Criteria components and reports (next requirements)
  build on threads and events and follow the same rules.
