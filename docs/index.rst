.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

lutshark-index
==============

A source-level cross-referencer for Intel/Altera Quartus FPGA projects, in
the spirit of Bootlin Elixir. It indexes a git repository and answers "what
connects to what": top-level ports to the SDC/QSF lines that constrain
them, wires to their drivers and loads, modules and entities to their
instantiations, and on through Platform Designer systems.

The primary use case is **code audit for security evaluation**. Every
reference carries a confidence level and every indexing run reports what
happened to every file.

lutshark-index is free software under the GNU Affero General Public License
v3.0 only, with a commercial licence available (see :doc:`process/licensing`).

.. toctree::
   :maxdepth: 2
   :caption: Using

   user/index

.. toctree::
   :maxdepth: 2
   :caption: Running a server

   admin/index

.. toctree::
   :maxdepth: 2
   :caption: Developing

   dev/index

.. toctree::
   :maxdepth: 2
   :caption: Contributing

   process/index

.. toctree::
   :maxdepth: 1
   :caption: Decisions

   adr/index
