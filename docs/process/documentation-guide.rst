.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Documentation guide
===================

This document describes how the lutshark-index documentation is
written, structured and built.

Tooling
-------

The documentation is written in reStructuredText and built with Sphinx.
It is published on Read the Docs. It is built with warnings treated as
errors (``-W``), locally and in CI, so a broken reference, a document
missing from every toctree or an inconsistent heading fails the build.

Set up a virtual environment once:

.. code-block:: sh

   python3 -m venv .venv && .venv/bin/pip install -r docs/requirements.txt

Build the HTML documentation:

.. code-block:: sh

   .venv/bin/sphinx-build -W -b html docs docs/_build/html

or run the same check as CI:

.. code-block:: sh

   scripts/checkpatch.sh docs

``scripts/checkpatch.sh`` uses ``.venv/bin/sphinx-build`` if it exists
and fails if no ``sphinx-build`` can be found. The output in
``docs/_build/`` is never committed.

Layout
------

``docs/user/``
   For people who use the web UI and read its results: navigation,
   confidence levels, coverage reports.

``docs/admin/``
   For people who deploy lutshark-index: configuration, authentication,
   TLS, the container image, third-party tools and their licences.

``docs/dev/``
   For developers: architecture, crate responsibilities, the frontend
   boundary, storage.

``docs/process/``
   The development process (this section).

``docs/adr/``
   Architecture decision records.

Put a document where its reader looks for it. Do not duplicate content
between sections; link to it instead.

When documentation is required
------------------------------

- A user-visible change (configuration, command line, web UI, JSON API,
  container behaviour, indexing results) comes with its documentation in
  the same series (:doc:`submitting-patches`).
- An architecture change comes with an ADR.
- A change to the process changes the documents in ``docs/process/``.
  ``CONTRIBUTING.md`` is a summary of them and is updated in the same
  series when it is affected.

Writing reStructuredText
------------------------

Every ``.rst`` file starts with the SPDX header, an empty line and the
document title:

.. code-block:: rst

   .. SPDX-License-Identifier: AGPL-3.0-only
   .. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

   Document title
   ==============

Conventions:

- Heading underlines: ``=`` for the document title, ``-`` for sections,
  ``~`` for subsections. The underline is at least as long as the
  heading text.
- Every new document is added to a ``toctree``.
- Refer to other documents with ``:doc:``; do not hard-code URLs of the
  published documentation.
- Use only directives built into docutils and Sphinx unless an extension
  has been added to the configuration in a reviewed change.
- Code and commands go in ``.. code-block::`` with a language
  (``sh``, ``toml``, ``rust``, ``text``). File names, identifiers,
  configuration keys and command names go in inline literals (double
  backquotes), for example ``server.source_url``.
- Write in English, precisely and in the present tense. Describe what
  the software does, not what it will do. Plans are marked as plans.
- Wrap prose at 80 columns or less.

Diagrams
--------

Diagrams are Graphviz ``.. graphviz::`` blocks in the reST source, so they
are reviewed and versioned like text and cannot drift from a separate
image file. The build renders them to SVG; ``conf.py`` sets the shared
style (``graphviz_dot_args``): pastel boxes with dark text on a
transparent background, readable in the day and night themes. Inside a
diagram:

- give every diagram a ``:caption:`` and an ``:alt:`` text;
- use the palette of the web UI: blue (``#e5f0fb``/``#1a73c8``) for
  components and pages, green (``#e8f5ee``/``#1d8a4e``) for data and
  ``resolved``, amber (``#fdf0dc``/``#b26a00``) for actors and entry
  points, red (``#fbe9eb``/``#c62f3b``) for refusals;
- draw planned parts dashed and grey (``style="rounded,dashed,filled"``,
  ``fillcolor="#f8fafb"``, ``color="#8d97a1"``) and say "planned" in the
  label.

Building the documentation needs the ``dot`` program (package
``graphviz``); CI and Read the Docs install it. ``README.md`` uses Mermaid
instead, because GitHub renders it and cannot render Graphviz.

Screenshots
-----------

Screenshots live in ``docs/_static/screenshots/`` and are used by the user
guide and ``README.md``. Take them from a server that indexes only
repositories whose content may be published (``demo-blinky`` and this
repository's fixtures), at 1280 pixels wide, in the day theme unless the
night theme is the point; compress them losslessly (``optipng -o2
-strip all``). Replace a screenshot in the same patch as the change that
alters what it shows, and describe it with an ``:alt:`` text.

Architecture decision records
-----------------------------

ADRs live in ``docs/adr/`` and are named ``NNNN-title.rst``: a
four-digit sequence number and a short lower-case title with hyphens.
Numbers are never reused.

Each ADR states its status, one of:

``proposed``
   Under discussion; nothing may assume the decision has been made.

``accepted``
   Decided. Code and documentation follow it.

``superseded``
   Replaced by a later ADR, which it names. The text is kept unchanged
   otherwise, so the history of decisions stays readable.

An ADR describes the context, the options considered, the decision and
its consequences. A decided ADR is not edited to change the decision; a
new ADR supersedes it.
