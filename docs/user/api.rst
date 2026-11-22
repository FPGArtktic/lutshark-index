.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

JSON API
========

All endpoints live under ``/api/v1/`` and return JSON. In
``auth.mode = "local"`` they use the same session cookie as the web
interface; without a valid session they answer ``401``. A missing permission
gives ``403`` with ``{"error": "missing permission <name>"}``.

``GET /api/v1/about``
   No authentication. Build facts required by AGPL section 13:

   .. code-block:: json

      {
        "name": "lutshark-index",
        "version": "0.1.0",
        "commit": "<40-hex git commit of the build>",
        "source_url": "https://github.com/FPGArtktic/lutshark-index",
        "source_link": "https://github.com/FPGArtktic/lutshark-index/tree/<commit>",
        "license": "AGPL-3.0-only"
      }

``GET /api/v1/whoami``
   The current principal: ``user`` (``null`` when anonymous), ``role``,
   ``permissions`` and ``auth_mode``.

``GET /api/v1/symbols?q=<text>[&project=<name>[&version=<version>]][&commit=<id>][&limit=<n>]``
   Permission ``search``. Symbols whose name contains ``q``
   (case-insensitive), sorted by name, at most ``limit`` (default 50, at
   most 500) per searched commit. By default the ``latest`` version of
   every project is searched; ``project`` restricts the search to that
   project's ``latest`` (``404`` if there is no such project), ``version``
   with ``project`` searches that branch, tag, ``latest`` or commit of it
   (``404`` if it has no such version), and
   ``commit`` searches exactly that commit (a full 40- or 64-digit id;
   ``400`` otherwise, ``404`` if it is not indexed). The result:

   .. code-block:: json

      {
        "results": [
          {"project": "demo-blinky", "version": "latest (main @ a0c3c6cf1444)",
           "commit": "<id>", "indexed": true, "symbols": [], "files": []}
        ],
        "commit": "<id, when exactly one commit was searched, else null>",
        "symbols": []
      }

   ``indexed`` is ``false`` for a project whose latest commit is still
   waiting for the indexer. ``files`` lists the indexed files whose path
   contains ``q`` (case-insensitive, at most ``limit``). The top-level
   ``commit`` and ``symbols`` repeat
   the only entry of ``results`` when there is exactly one. Symbols use
   the frontend schema (see :doc:`../dev/frontend-boundary`). A server
   without projects searches the most recently indexed commit.

``GET /api/v1/coverage[?project=<name>][&commit=<id>]``
   Permission ``view_coverage`` (roles ``auditor`` and ``admin``). With
   ``project`` or ``commit``, the report of that version:
   ``{"commit": ..., "summary": {"indexed": n, "partial": n, "skipped": n,
   "failed": n}, "report": {"entries": [...]}}``. Without either, one
   summary per project:
   ``{"projects": [{"project": ..., "version": ..., "commit": ...,
   "summary": {...}}]}`` (``summary`` is ``null`` while the commit waits
   for the indexer).

``GET /api/v1/comments?project=<name>[&path=<file>]``
   Permission ``view_comments`` (roles ``auditor`` and ``admin``). The
   review threads of a project, or of one file, oldest first:
   ``{"project": ..., "threads": [{"id": n, "anchor": {"project": ...,
   "commit": ..., "path": ..., "start": n, "end": n, "excerpt": ...},
   "resolved": null | {"at": t, "actor": ...}, "comments": [...],
   "events": [...]}]}``. ``comments`` is the current state (every text
   in ``revisions``, ``deleted`` once deleted); ``events`` is the complete
   log: ``{"id": n, "at": t, "actor": ..., "action": "comment" | "edit"
   | "delete" | "resolve" | "reopen", ...}``. Times are Unix seconds
   (UTC); ``actor`` is ``null`` for the anonymous principal of mode
   ``none``. ``finding`` is ``null`` or the current classification:
   ``{"verdict": "pass" | "fail" | "inconclusive" | "n/a" | null,
   "components": [{"catalogue", "version", "id", "title"}],
   "classified": {"at", "actor"}}``; every classification is also an
   event of action ``classify``. See :doc:`comments` and :doc:`findings`.

``GET /p/<project>/report?...&format=md``
   Permission ``view_comments``. A report as Markdown
   (``text/markdown``, downloaded as a file); ``format=html`` is the
   printable page. Parameters in :doc:`reports`.

``GET /api/v1/criteria``
   Permission ``view_comments``. The loaded criteria catalogues:
   ``{"catalogues": [{"key", "name", "version", "source", "note",
   "origin", "families": [{"id", "title", "description", "components":
   [{"id", "title", "description"}]}]}]}``.

``GET /healthz``
   Liveness probe; returns ``ok``. No authentication.
