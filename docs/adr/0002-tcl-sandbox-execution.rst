.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

ADR-0002: Execute Tcl-based files in a sandboxed interpreter
============================================================

:Status: accepted
:Date: 2026-11-20

Context
-------

SDC, QSF, QIP and Platform Designer ``_hw.tcl`` files are Tcl programs.
Real projects use variables, loops, procedures and ``foreach`` over port
lists to generate constraints. A static parser misses or misreads such
constructs, which for an audit tool means silently wrong answers.

Executing the files is the only faithful way to see the commands they issue,
but the files come from the repository under audit and must be treated as
hostile.

Decision
--------

Tcl-based files are executed in an isolated Tcl *safe* interpreter in which
Quartus commands are replaced by substitute commands that only record their
arguments and source location. The sandbox (``lutshark-tcl``):

* has no network access and no way to enable it;
* can read files only below configured read-only roots;
* enforces time and memory limits with hard upper bounds (60 s, 1 GiB);
* allows only an explicit command list: a safe core subset (no ``exec``,
  ``open``, ``socket``, ``source``, ``load``, ``file``, ``interp``,
  ``eval``, ``uplevel``, ...) plus the substitute commands.
  ``SandboxPolicy::validate`` rejects anything else.

Calls of unknown commands are recorded and the file is reported as
``partial``; they are never executed. Static-only parsing is not used.
Nothing outside ``lutshark-tcl`` runs ``tclsh``, ``quartus_*`` or a shell on
repository content.

Consequences
------------

* Constraints produced by loops and procedures are seen as Quartus would see
  them.
* The interpreter is a security boundary; changes to the allow-list or the
  substitute commands need two maintainer approvals.
* The interpreter implementation is not chosen yet; the current evaluator
  validates the policy and returns ``NotImplemented``.
