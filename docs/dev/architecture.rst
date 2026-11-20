.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Architecture
============

Crates
------

.. code-block:: text

   lutshark-web  (binary `lutshark`)
     |-- lutshark-auth          roles, permissions, Argon2id, sessions, login limits
     |-- lutshark-store         IndexStore trait, in-memory store (SQLite planned)
     |-- lutshark-hdl-verilog   Verilog/SystemVerilog frontend (backend open, ADR-0003)
     |-- lutshark-hdl-vhdl      VHDL frontend (vhdl_lang planned)
     |-- lutshark-lexical       Elixir-style lexical index + highlighting (ADR-0005)
     |-- lutshark-git           read-only repository access (gix, isolated)
     |-- lutshark-tcl           sandboxed Tcl for SDC/QSF/QIP/_hw.tcl (ADR-0002)
     `-- lutshark-model         core types and the Frontend trait

Dependencies point strictly downward: ``web -> {auth, store, frontends,
tcl} -> model``. ``lutshark-model`` depends on nothing in the workspace.
Frontends never depend on each other, on ``store`` or on ``web``.
``lutshark-auth`` does not depend on ``lutshark-model``.

Data flow
---------

1. The indexer reads files of one commit from the git object store (not
   from a writable checkout) and hands them to every frontend whose
   ``accepts`` returns true, as a ``FrontendInput``.
2. Each frontend returns a ``FrontendOutput``: symbols, references and a
   coverage entry for every input file. ``FrontendOutput::validate`` checks
   the invariants against the input.
3. ``IndexStore::put`` stores the output per (commit, frontend) after
   ``check_consistency``.
4. The web server answers queries for a named commit (default: the latest).

Frontends in order: ``tcl`` (SDC, QSF, QIP, ``_hw.tcl`` evaluated in the
sandbox; constraint references), ``lexical`` (HDL and other Tcl;
declarations and name references, ADR-0005), then the semantic HDL stubs.
Each file goes to the first frontend that accepts it. After all frontends
ran, the indexer links names in constraint references to ports of the
``TOP_LEVEL_ENTITY`` named by the QSF (``resolved``), or to the only port
of that name (``heuristic``); otherwise they stay ``unresolved`` with the
reason in the detail.

Invariants
----------

* Every reference carries a confidence level; ``ReferenceTarget::Unresolved``
  if and only if ``Confidence::Unresolved``.
* Every input file appears exactly once in the coverage report, with a
  reason unless it is ``indexed``.
* Every symbol and reference records its provenance (frontend, version,
  commit).
* Repository content is hostile. Paths are validated (``RepoPath`` never
  escapes the root), Tcl-based files run only inside the ``lutshark-tcl``
  sandbox, nothing runs a shell, ``tclsh`` or ``quartus_*`` on repository
  content, and nothing accesses the network while indexing or serving.
* ``unsafe`` code is forbidden in the workspace.

Web server
----------

``lutshark-web`` is an axum application. Handlers resolve the principal and
check a ``Permission`` explicitly through ``access()``. HTML is rendered on
the server with every dynamic value escaped; there is no JavaScript, and
the Content-Security-Policy forbids scripts and inline styles. The page
footer links to the source of the running commit (AGPL section 13), which
``build.rs`` embeds at compile time. HTTPS is served with rustls and
aws-lc-rs (:doc:`../adr/0004-tls-post-quantum`).
