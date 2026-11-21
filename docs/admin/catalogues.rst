.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Criteria catalogues
===================

Findings are tagged with components of criteria catalogues
(:doc:`/user/findings`). CC 3.1 R5 and CC:2022 are built in. A
certification body or a lab often has its own components, which lutshark
cannot know in advance; add them as catalogue files.

Adding a catalogue
------------------

1. Create a directory in the data volume, for example
   ``/var/lib/lutshark/catalogues``, and set it in the configuration:

   .. code-block:: toml

      [review]
      catalogue_dir = "/var/lib/lutshark/catalogues"

2. Put one ``.toml`` file per catalogue there (format below). Other files
   are ignored.
3. Run ``lutshark check-config``, which loads the catalogues exactly as the
   server does, then restart the server. Catalogues are read at start
   only.

A broken file, a repeated component id or a key that another catalogue
already uses stops the server with the file name, so a catalogue is never
used half-loaded.

Format
------

.. code-block:: toml

   key = "lab-hw"                       # unique: letters, digits, . _ -
   name = "Lab hardware scheme"         # recorded in findings
   version = "2026.1"                   # recorded in findings
   source = "Scheme document LAB-HW-01, issue 3"
   note = "Optional remark shown with the catalogue."

   [[family]]
   id = "LAB_DBG"
   title = "Debug interfaces"
   description = "What the family is about."
   components = [
     ["LAB_DBG.1", "JTAG locked in production"],
     { id = "LAB_DBG.2", title = "Debug UART disabled", description = "Full requirement text." },
   ]

Components are written either as ``["id", "title"]`` or as a table with
an optional ``description``, which the form shows as a tooltip. A file may
hold at most 4 MiB.

Changing a catalogue
--------------------

A finding records the catalogue name, version, component id and title it
was tagged with. Editing a catalogue file therefore never changes existing
findings, and removing one leaves its components on the findings (the form
keeps them selectable). Give a new edition of a scheme a new ``version``,
so findings show which edition they refer to.

To use a corrected copy of a built-in catalogue, give the copy its own
``key`` (for example ``cc-2022-lab``); built-in keys cannot be reused.

Built-in catalogues
-------------------

The built-in files are in ``crates/lutshark-web/catalogues/``. They list
the component ids and titles of Part 3 of the standard and short family
descriptions written for lutshark; they do not reproduce the text of the
standard, whose licence does not clearly allow redistribution. The
CC:2022 composition families and ALC_TDA carry a ``note`` until a
maintainer has checked them against the published document. Corrections
are welcome as patches to these files.
