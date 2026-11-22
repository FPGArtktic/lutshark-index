.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Reports
=======

A report collects findings and review threads of a project (see
:doc:`findings` and :doc:`comments`) into one document that evaluators can
quote in the evaluation technical report. It downloads as a PDF, as
Markdown, or opens as a print-ready page.

Reports need the permission ``view_comments`` (roles ``auditor`` and
``admin``).

Making a report
---------------

1. Click **Report** in the toolbar of any page of the project, next to
   **Security Evaluation Comments** (the comment list has the same button;
   or go to ``/p/<project>/report``).
2. Choose the contents: **findings** (default), **open threads** or **all
   threads**; optionally a verdict, a component, and whether to include the
   edit history of comments. **Apply filters** updates the list and ticks
   every item that matches.
3. Untick items you do not want. Only ticked items go into the report; if
   none is ticked, the form says so instead of making an empty report.
4. Click **Download PDF**, **Printable report** or **Download Markdown**.

.. figure:: ../_static/screenshots/report-form.png
   :alt: Report selection with contents, filters and a list of threads
         with checkboxes
   :width: 100%

   Choosing what goes into a report.

The PDF is typeset by lutshark itself (Typst, ADR-0012): A4, page numbers,
the header table, the summary, and one section per item with the quoted
lines and the discussion. Comment texts are passed to the typesetter as
data, never as markup. The printable report can also be printed from the
browser; its print layout hides the navigation, uses black on white and
keeps the footer with the link to the source code of the running lutshark.

.. figure:: ../_static/screenshots/report-html.png
   :alt: Printable report with the header table, verdict summary, a table
         of components and the first findings with quoted code
   :width: 100%

   The printable report.

What a report contains
----------------------

Header
   Project, when and by whom it was generated, the lutshark version and
   build commit with the link to its source, the latest version of the
   project (branch and full commit id), the selection and the number of
   items.

Summary
   The number of items per verdict, and a table of every component cited
   with the items that cite it: the evidence per assurance component.

One section per item
   Verdict, the evaluator's rationale, components (with the catalogue name and version recorded when
   tagged), file, line range and the **full commit id** the code is quoted
   from, open or resolved, whether the lines are **unchanged in the latest
   version** (checked against the repository, not guessed), the quoted
   lines with their numbers, and the discussion with authors and times.
   Deleted comments appear as such; with *include edit history* every
   earlier text is listed.

A report quotes source lines; it does not cite cross-references, and says
so. Comment texts are escaped, so nothing a reviewer typed can change the
layout of the report or run in a browser that opens it.

.. graphviz::
   :caption: From the review data to the document.
   :alt: Threads and findings are filtered by a selection into a report,
         rendered as a PDF typeset by lutshark, a printable page or
         Markdown.

   digraph report {
     rankdir=LR;
     data [label="Threads and findings\n(review data)", fillcolor="#e5f0fb", color="#1a73c8"];
     sel [label="Selection\nscope, verdict,\ncomponent, items", shape=diamond, style=filled, fillcolor="#fdf0dc", color="#b26a00"];
     html [label="Printable page", fillcolor="#e8f5ee", color="#1d8a4e"];
     pdf [label="PDF download\n(Typst, in process)", fillcolor="#e8f5ee", color="#1d8a4e"];
     md [label="Markdown\ndownload", fillcolor="#e8f5ee", color="#1d8a4e"];
     etr [label="Evaluation\ntechnical report"];
     data -> sel; sel -> pdf; sel -> html; sel -> md; pdf -> etr; md -> etr;
   }

URLs
----

The selection is in the URL, so a report can be bookmarked or regenerated
later:

``/p/<project>/report?scope=findings|open|all&verdict=<v>&component=<id>&history=1&format=pdf|html|md``

``sel=1`` with one ``t=<thread id>`` per item restricts the report to
those threads. Without ``format`` the selection page is shown.
