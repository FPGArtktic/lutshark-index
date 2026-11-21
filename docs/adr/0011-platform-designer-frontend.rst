.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0011: Platform Designer frontend and cross-frontend linking
===============================================================

:Status: accepted
:Date: 2026-11-21

Context
-------

Reference scenario 4 asks for navigation through Platform Designer:
component -> interface -> exported signal -> HDL port. The facts are
spread over three kinds of file, each read by a different frontend:

* ``.qsys`` system files (XML): instances (``<module kind=..>``),
  exported interfaces (``<interface internal="inst.iface">``) and
  connections (``<connection start=.. end=..>``, with the base address of
  memory-mapped ones). Quartus Pro writes ``kind="altera_generic_component"``
  and names the ``.ip`` file that defines the instance in a
  ``logicalView`` parameter;
* newer Quartus Pro releases (26.1, for example) write ``.qsys`` as an
  IP-XACT ``<ipxact:design>`` instead: the same facts sit in Altera vendor
  extensions (``<altera:module>`` with the instance name as the
  ``ipxact:library`` of its ``<altera:entity_info>``, its ``logicalView``
  as a parameter, ``<altera:connection>``, ``<altera:interface_mapping>``
  for exports). In a public Agilex 7 example design every connection end
  point of all four systems names such a library;
* IP-XACT ``.ip`` files (Quartus Pro, ``spirit:`` or ``ipxact:``
  namespace): the IP variation and its bus interfaces. Quartus Pro writes
  the variation name (the file name, also the generated module) as the
  VLNV *library*; the VLNV *name* is often the generic component type
  (``clock_in``). In a public Quartus Pro repository the library equals
  the file name in all 221 ``.ip`` files, the name in 124;
* ``_hw.tcl`` component descriptions, already evaluated in the Tcl
  sandbox (ADR-0006): ``set_module_property NAME``, ``add_interface``,
  ``add_interface_port`` and the fileset ``TOP_LEVEL`` module;
* the HDL, read by the lexical index (ADR-0005), which instantiates the
  module Quartus generates for a system and connects its ports
  ``<export>_<signal>``.

``.qsys`` files are untrusted input like everything else in a
repository: an XML reader must not fetch or expand anything.

Options considered for reading XML:

* **quick-xml** (MIT, one dependency, ``memchr``, already in the tree): a
  pull parser on the in-memory text. It does not process DTDs and decodes
  only the predefined entities and character references, so there is no
  external entity and no entity expansion. Attribute values borrow from
  the input, so their byte offsets give exact line and column positions.
* **roxmltree** / **xml-rs**: tree or event parsers with the same safety
  properties, but larger or without position information for attributes.
* **A hand-written reader**: no dependency, but well-formedness checks
  and entity decoding would be ours to get right on hostile input.

Decision
--------

A new frontend crate, ``lutshark-qsys``, reads ``.qsys`` and ``.ip``
files with quick-xml, default features off. Both ``.qsys`` formats are
read into the same structure. For a system it emits the
system, its instances and its exported interfaces as symbols; per
instance an instantiation of its component type (or of its
``logicalView`` path), located on the instance; per end point and export a reference to the instance in the
same file (``exact``: the file names it and instance names are unique in
a system) and an unresolved reference ``inst.iface`` to the interface.
For an IP-XACT component it emits the component and its bus interfaces.

The Tcl frontend additionally emits, for ``_hw.tcl`` files, the component
and its interfaces as symbols, an ``exact`` reference from each
``add_interface_port`` to its interface, an unresolved reference to the
HDL port it maps, and an unresolved reference to each fileset top-level
module.

A linking pass in ``lutshark-web`` (``platform.rs``) runs after all
frontends, like the constraint linking, and joins them. Confidence:

* instance -> component type, and end point -> component interface:
  ``heuristic``. The only component or system with that name in the
  repository is taken; Platform Designer's IP search paths are not
  evaluated and the Quartus IP library is not in the repository.
* instance -> ``.ip`` file named by ``logicalView`` (Quartus Pro):
  ``resolved``, because the system names the file; the path is taken
  relative to the system file and may not leave the repository. End
  points of such instances inherit ``resolved``.
* ``_hw.tcl`` top level -> HDL module: ``resolved`` when exactly one
  module of that name lies in the component's directory tree (fileset
  paths are relative to the ``_hw.tcl``), ``heuristic`` when the only one
  lies elsewhere. Interface port -> HDL port inherits that level.
* HDL instantiation of a system name (lexical, no declaration found) ->
  the system, and an undeclared ``<export>_<signal>`` name in the same
  file -> the exported interface: ``heuristic`` (the longest matching
  export wins; ties are left unresolved).
* Any other mention without a declaration (lexical, not C/C++) of the
  name of exactly one system or component, for example in the
  ``qsys-script`` that generates a system: ``heuristic``.

A candidate that is not unique is never chosen; the reference stays
``unresolved`` with the reason in its detail. Library IP that is not in
the repository is therefore listed as unresolved, not hidden.

Consequences
------------

* One new dependency (quick-xml, MIT), justified above and checked by
  ``cargo deny``.
* Frontends still do not depend on each other; joining their outputs is
  the web crate's job, which already depends on all of them.
* ``.qsys`` and IP-XACT ``.ip`` files are ``indexed`` (or ``failed`` with
  the XML error and line). Port maps of IP-XACT bus interfaces are not
  used yet: the generated HDL of an IP variation is normally not in the
  repository. The IP-XACT reader is tested on hand-written files in the
  shape of the Quartus Pro 17.1 output, not on a Quartus Pro fixture.
* The links into the HDL are only as good as the lexical index. When a
  semantic HDL frontend exists, the generated-port step can use real port
  connections instead of name prefixes.
* Evaluating ``IP_SEARCH_PATHS`` from the QSF, and the order in which
  Platform Designer searches, would allow ``resolved`` component links;
  that is future work.
