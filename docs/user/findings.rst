.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Findings and Common Criteria components
=======================================

A review thread (:doc:`comments`) becomes a **finding** when it is tagged
with the evaluation criteria it is evidence for, for example
``ADV_ARC.1`` (security architecture: domain separation, self-protection,
non-bypassability) or ``ADV_IMP.1`` (implementation representation), and
given a verdict: **pass**, **fail**, **inconclusive** or **n/a**. The
discussion and the finding stay in one place, with one history.

Findings need the same permissions as comments: ``view_comments`` to see
them, ``comment`` to classify (roles ``auditor`` and ``admin``).

.. figure:: ../_static/screenshots/finding-thread.png
   :alt: Thread with a red fail verdict, the components ADV_ARC.1 and
         ADV_IMP.1 in its header and the finding block below the commented
         code
   :width: 100%

   A thread classified as a failed finding for ADV_ARC.1 and ADV_IMP.1.

Classifying a thread
--------------------

1. Click **Mark as Common Criteria finding…** (or **Change Common
   Criteria finding…**) under a thread.
2. Choose a verdict, or leave *not decided*, and write the **rationale**:
   why this verdict and these components. It is recorded with the finding,
   shown in the thread and quoted in reports; changing only the rationale
   is a new classification in the history. **Save finding** below the
   rationale saves without scrolling to the components.
3. Tick the components. Each catalogue is a collapsible section with its
   families: the classes that apply to source code (ADV, ATE, AVA) first,
   the other classes folded under *Other assurance classes* unless
   something in them is selected. The family description says what the
   family is about. *CC catalogues* in the sidebar lists the loaded
   catalogues.
4. Click **Save finding**.

.. figure:: ../_static/screenshots/finding-form.png
   :alt: Classification form with verdict radio buttons and the ADV
         families of CC 3.1 R5 with checkboxes
   :width: 100%

   The classification form.

The finding records, for every component, the catalogue name and version
and the component title as they were at that moment. Later changes to a
catalogue therefore never change what an evaluator recorded; a component
of a catalogue that is no longer loaded stays on the finding and in the
form.

Each save is an event in the thread's history: *Finding history* lists
every classification with author and time. Saving no verdict and no
component makes the thread a plain thread again; the history keeps the
earlier classifications.

.. graphviz::
   :caption: A thread, its classifications and the report they feed.
             Every arrow is a stored event.
   :alt: A comment thread is classified, re-classified and possibly
         cleared; each classification is kept and the latest is the
         finding used by the findings list and, later, the report.

   digraph finding {
     rankdir=LR;
     t [label="Thread\nline range at a commit", fillcolor="#e5f0fb", color="#1a73c8"];
     f1 [label="Classified\ninconclusive\nADV_ARC.1"];
     f2 [label="Re-classified\nfail\nADV_ARC.1, ADV_IMP.1", fillcolor="#fbe9eb", color="#c62f3b"];
     list [label="Findings tab\nand API", fillcolor="#e8f5ee", color="#1d8a4e"];
     rep [label="Report\nMarkdown / PDF", fillcolor="#e8f5ee", color="#1d8a4e"];
     t -> f1 [label="classify"];
     f1 -> f2 [label="classify"];
     f2 -> list [label="current finding"];
     list -> rep;
   }

The findings of a project
-------------------------

The **CC findings** tab of the project comment list (``/p/<project>/comments``)
shows only threads that are findings, with the number of findings per
verdict and every component used. Click a component to see only the
findings tagged with it; that is the evidence for one assurance component.

.. figure:: ../_static/screenshots/finding-list.png
   :alt: Findings tab with verdict counts, component chips and the
         findings grouped by file
   :width: 100%

   The findings of a project, filtered by component.

**Report** on the comment list turns the findings into a document
(:doc:`reports`). The API ``/api/v1/comments`` returns the current ``finding`` of every
thread and all ``classify`` events (see :doc:`api`).

Catalogues
----------

**Catalogues** (``/criteria``) lists the loaded catalogues and their
components. Two are built in:

* **CC 3.1 R5**: the assurance classes ADV, AGD, ALC, ASE, ATE and AVA of
  Common Criteria 3.1 Revision 5, Part 3;
* **CC:2022**: the same classes of CC:2022 Revision 1, Part 3, including
  the composition components and ALC_TDA.

They contain component ids and titles and a short description of each
family in our own words, not the text of the standard: read the standard
for the requirements. Note that CC has no ``ADV_ARC.2``; ADV_ARC has a
single component. Scheme- or lab-specific catalogues are added by an
administrator (:doc:`../admin/catalogues`).
