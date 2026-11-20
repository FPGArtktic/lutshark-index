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

``GET /api/v1/symbols?q=<text>[&commit=<id>][&limit=<n>]``
   Permission ``search``. Symbols whose name contains ``q``
   (case-insensitive), sorted by name. ``commit`` defaults to the latest
   indexed commit and must be a full 40- or 64-digit id (``400`` otherwise,
   ``404`` if not indexed). ``limit`` defaults to 50, at most 500. The
   result is ``{"commit": ..., "symbols": [...]}`` with symbols in the
   frontend schema (see :doc:`../dev/frontend-boundary`). ``commit`` is
   ``null`` when nothing is indexed yet.

``GET /api/v1/coverage[?commit=<id>]``
   Permission ``view_coverage`` (roles ``auditor`` and ``admin``).
   ``{"commit": ..., "summary": {"indexed": n, "partial": n, "skipped": n,
   "failed": n}, "report": {"entries": [...]}}``.

``GET /healthz``
   Liveness probe; returns ``ok``. No authentication.
