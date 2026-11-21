.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0012: PDF reports typeset in process with Typst
===================================================

:Status: accepted
:Date: 2026-11-22
:Supersedes: the PDF part of ADR-0010

Context
-------

ADR-0010 made reports available as Markdown and as a print-ready page,
with the PDF made by the browser's *Save as PDF*. The owner then asked for
the PDF as a downloaded file (2026-11-21): evaluators attach the report to
the evaluation technical report, and printing from the browser gives
results that depend on the browser.

The options of ADR-0010 were reconsidered:

* **Typst** as a library: real line and page breaking, tables, page
  numbers, all scripts; Apache-2.0. A large dependency tree and a higher
  minimum Rust version (1.92).
* **pdf-writer or krilla** with our own layout code: small, but line and
  page breaking and tables written and maintained by us.
* **An external converter** (WeasyPrint) in the image: a new external
  process and Python in the container.

The owner chose Typst (2026-11-21).

Decision
--------

A new crate, ``lutshark-pdf``, compiles a Typst template in process and
exports a PDF. ``/p/{project}/report?format=pdf`` (the **Download PDF**
button) builds the same report data as the Markdown and the printable
page, serialises it as JSON and passes it to the template as
``sys.inputs.data``.

* **Data, not markup.** The template reads the JSON and sets every string
  as text. Nothing a reviewer wrote is pasted into Typst source, so a
  comment cannot change the layout or run Typst code; a test feeds Typst
  markup as data and expects it to be printed, not evaluated.
* **No file or network access.** The Typst world serves only the
  template; every other file and every package import is refused, and
  ``datetime.today()`` is unavailable (dates come from the data).
* **Fonts.** Only fonts embedded in ``lutshark-pdf`` are used: Roboto
  (2017 release, Apache-2.0) for text and Go Mono (BSD-3-Clause) for code,
  both with the Polish letters. The fonts shipped with Typst
  (``typst-assets``) are not used: Libertinus Serif is under the SIL Open
  Font License and DejaVu Sans Mono under the Bitstream Vera licence, and
  the owner declined both licences (2026-11-22). Font files and licence
  texts are in ``crates/lutshark-pdf/fonts/``, listed in ``NOTICE`` and
  copied into container images.
* **Licence exceptions.** Two dependencies fall outside the ``deny.toml``
  allow-list. The owner approved them as single-crate exceptions
  (2026-11-22), in ``deny.toml`` and ``about.toml``: ``roman-numerals-rs``
  (0BSD OR CC0-1.0, public-domain-like) and ``ar_archive_writer``
  (Apache-2.0 WITH LLVM-exception, build time only).
* **Advisories.** ``quick-xml`` 0.38.4 has two advisories
  (RUSTSEC-2026-0194, quadratic time on the duplicate-attribute check;
  RUSTSEC-2026-0195, unbounded namespace allocation). It comes only through
  Typst's bibliography support (``typst-library`` -> ``hayagriva`` 0.10.1 ->
  ``citationberg`` 0.7.0), which has no release with the fixed
  ``quick-xml`` (0.41 or later) yet. The vulnerable code parses CSL
  citation styles; the report template uses no bibliography and the Typst
  world refuses every file, so no repository or user XML can reach it.
  The owner approved ignoring both advisories in ``deny.toml``
  (2026-11-22). **Remove the two entries** when Typst depends on a
  ``citationberg`` with ``quick-xml`` 0.41 or later.
* **Memory.** Typst memoises across compilations; the cache is evicted
  after every report, so a long-running server does not grow with each
  one.

Markdown and the print-ready page stay as they are.

Consequences
------------

* Reports download as PDF with the same content and invariants as the
  other formats (tool version and build commit, full commit ids, no
  cross-references cited).
* The workspace's minimum Rust version rises from 1.88 to 1.92.
* The binary grows by the Typst compiler and about 1.6 MB of fonts; the
  dependency tree grows by about 230 crates, all checked by
  ``cargo deny``.
* Typesetting runs on the blocking thread pool; a very large report takes
  correspondingly longer.
