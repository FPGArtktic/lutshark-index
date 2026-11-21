.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0010: Reports as Markdown and print-ready HTML; PDF from the browser
========================================================================

:Status: accepted; the PDF part superseded by ADR-0012
:Date: 2026-11-21

Context
-------

Evaluators need the selected findings and comments as a document for the
evaluation technical report, in Markdown and PDF (owner requirement 7).
The PDF engine was an open decision: it must run in-process or be a
recorded external tool, need no network, and have licences within
``deny.toml``. Reports contain Polish and other non-ASCII text.

Options considered:

* **typst** as a library: best typography, but a large dependency tree,
  and its bundled fonts are licensed OFL-1.1, which ``deny.toml`` does not
  allow (an exception would need its own approval).
* **pdf-writer** with an embedded Apache-2.0 font: small and permissive,
  but line breaking, page breaking and tables written by hand.
* **An external converter** (for example weasyprint) in the image: a new
  external process and a larger image.
* **Markdown plus a print-ready HTML page**, the PDF made by the browser's
  *Save as PDF*.

Decision
--------

The owner chose the last option (2026-11-21). ``/p/{project}/report``
renders the selection as a page with a print stylesheet (``@media
print``: no navigation, black on white, code lines and comments kept
together, the AGPL source footer kept) and as a Markdown download. The
same data and the same invariants feed both: tool version and build
commit, full commit ids of every quoted range, an explicit statement that
no cross-references are cited, and escaped user text.

Consequences
------------

* No new dependency and no licence exception; any script the browser can
  show is printed correctly, Polish included.
* Producing a PDF is a manual step in the browser; there is no PDF API.
  If one is needed later (batch export, signing), an in-process engine
  can be added behind the same report data, with its own ADR.
* Page layout depends on the browser's print engine; the print stylesheet
  is tested by eye on Firefox and Chromium-based browsers.
