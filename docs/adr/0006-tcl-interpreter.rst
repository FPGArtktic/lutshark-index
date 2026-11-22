.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0006: Own Tcl interpreter in Rust for the sandbox
=====================================================

:Status: accepted
:Date: 2026-11-20

Context
-------

ADR-0002 decided that SDC, QSF, QIP and ``_hw.tcl`` files are executed in a
sandboxed Tcl interpreter whose Quartus commands are substitute commands
that only record their calls. It left the implementation open. The
candidates were:

* embedding the C Tcl library (``libtcl``) and using a safe interpreter
  (``interp create -safe``) with hidden commands;
* the pure-Rust ``molt`` crate, a Tcl-like interpreter;
* an interpreter for a safe Tcl subset written for lutshark-index.

Requirements from the audit use case: every recorded command must carry the
exact file line of the command, also inside ``foreach``/``for``/``if``/
``proc`` bodies, plus the chain of procedure call sites; hostile input must
not be able to reach files, processes or the network; time and memory must
be bounded.

Decision
--------

``lutshark-tcl`` contains its own interpreter for a safe subset of Tcl 8.6
(module ``interp``), exposed as ``SandboxEvaluator``.

* **No C, no unsafe.** Embedding ``libtcl`` needs FFI (``unsafe``, which
  the workspace forbids), a C toolchain in the build and a large C attack
  surface processing hostile input. The safe-interpreter mechanism hides
  commands rather than not having them.
* **Only allow-listed commands exist.** The interpreter implements exactly
  the commands of ``CORE_SAFE_COMMANDS`` and ``SUBSTITUTE_COMMANDS`` that the
  policy allows. There is no ``exec``, ``open``, ``socket``, ``source``,
  ``interp``, ``eval``, ``uplevel``, ``info``, ``clock`` or ``env`` to hide
  or forget to hide: calls to them are recorded as unknown and never
  executed. ``file`` exists only as ``file join``, which joins path strings
  without touching the file system; its other subcommands are refused with
  a Tcl error (amendment below).
* **Exact source locations.** Braced and literal words keep the byte span
  they came from; bodies are parsed relative to that span, so a command in a
  loop or procedure body reports its own line. ``molt`` and ``libtcl`` do not
  expose this information in a usable form. Code built at run time reports
  the line of the command that evaluated it.
* **Limits.** A step budget (200 000 steps per second of the time limit),
  a wall-clock deadline, accounting of all bytes held in variables and in the
  result against the memory limit, and a nesting limit of 256 evaluation
  levels are enforced inside the interpreter loop, without relying on OS
  facilities.
* ``molt`` was rejected because it is unmaintained, implements its own
  command set (which would have to be audited and pruned) and does not track
  source locations through nested bodies.

Consequences
------------

* The supported Tcl subset is what Quartus constraint and component files
  use in practice; gaps (no ``regexp``/``regsub``, no namespaces beyond
  ``::name`` variables, no big integers, no ``global``/``info``/``eval``)
  show up as recorded unknown commands or Tcl errors in the evaluation
  result, never as silent omissions.
* The interpreter is a security boundary inside this crate; changes to it
  get the same review as changes to the allow-list (two maintainers).
* No new dependency: ``lutshark-tcl`` depends only on ``lutshark-model``
  and ``thiserror``.

Amendment: ``file join`` and ``quartus(qip_path)`` (2026-11-22)
---------------------------------------------------------------

Per-project compilation (ADR-0014) needs the file lists of QSF and QIP
files, and Quartus-generated QIPs build every path as
``[file join $::quartus(qip_path) "x.v"]``. With the owner's approval:

* ``file join`` is implemented as pure string joining with Tcl's rules
  (a component starting with ``/`` starts over, empty components vanish).
  Every other ``file`` subcommand is refused; a test lists them.
* When a QIP is evaluated, ``quartus(qip_path)`` holds the QIP's directory
  rooted at the repository root (``/ip/pll``), so that paths built from it
  can be told apart from paths relative to the project file.

