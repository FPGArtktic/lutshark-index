.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Architecture
============

Crates
------

.. graphviz::
   :caption: Workspace crates. Arrows point from a crate to what it uses;
             nothing points back.
   :alt: Dependency graph of the workspace crates.

   digraph crates {
     rankdir=LR;
     node [width=1.9];
     web [label="lutshark-web\nbinary lutshark: axum, TLS, HTML", fillcolor="#fdf0dc", color="#b26a00"];
     auth [label="lutshark-auth\nroles, Argon2id, sessions"];
     store [label="lutshark-store\nIndexStore: memory, SQLite"];
     git [label="lutshark-git\ngix, read-only"];
     tcl [label="lutshark-tcl\nsandboxed Tcl"];
     lex [label="lutshark-lexical\nlexical index, colouring"];
     qsys [label="lutshark-qsys\nPlatform Designer XML"];
     pdf [label="lutshark-pdf\nTypst, PDF reports"];
     build [label="lutshark-build\nMakefile lists, declared builds"];
     v [label="lutshark-hdl-verilog\nslang helper, ADR-0003"];
     vh [label="lutshark-hdl-vhdl\nvhdl_lang, ADR-0013"];
     model [label="lutshark-model\ntypes, Frontend trait", fillcolor="#e8f5ee", color="#1d8a4e"];
     web -> {auth store git tcl lex qsys pdf build v vh};
     {store git tcl lex qsys build v vh} -> model;
   }

Dependencies point strictly downward: ``web -> {auth, store, frontends,
tcl} -> model``. ``lutshark-model`` depends on nothing in the workspace.
Frontends never depend on each other, on ``store`` or on ``web``.
``lutshark-auth`` and ``lutshark-pdf`` do not depend on ``lutshark-model``.

Data flow
---------

.. graphviz::
   :caption: Indexing a commit and answering a request.
   :alt: Pipeline from the repositories directory through the catalog,
         git, the frontends and the store to the web pages.

   digraph flow {
     rankdir=LR;
     repos [label="repos root\none git repo\nper project", shape=folder, fillcolor="#fdf0dc", color="#b26a00"];
     cat [label="Catalog\nscan every\nscan_interval_secs"];
     git [label="lutshark-git\nfiles of one commit\n(object store)"];
     subgraph cluster_fe {
       label="Frontends, first that accepts a file"; style="rounded,dashed"; color="#8d97a1";
       tcl [label="tcl\nSDC QSF QIP _hw.tcl"];
       qsys [label="qsys\n.qsys systems"];
       vhdl [label="vhdl\nvhdl_lang"];
       lex [label="lexical\nC/C++, other Tcl"];
       hdl [label="verilog\nslang"];
     }
     link [label="hdl_link\ncross-language instances;\nconstraints::link\nports, top entity;\nplatform::link\nPlatform Designer"];
     store [label="IndexStore\nper commit", shape=cylinder, fillcolor="#e8f5ee", color="#1d8a4e"];
     web [label="Web pages\nand /api/v1"];
     repos -> cat -> git;
     git -> {tcl qsys vhdl lex hdl};
     {tcl qsys vhdl lex hdl} -> link -> store -> web;
     web -> cat [label="unknown commit:\nindex on demand", style=dashed, constraint=false];
   }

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
``TOP_LEVEL_ENTITY`` of the file's Quartus project (``resolved``; a project
is a QSF and its directory, see ``constraints.rs``), or to the only port
of that name when no top-level entity is known (``heuristic``); otherwise
they stay ``unresolved`` with the reason in the detail. Platform Designer
facts are then joined across frontends (``platform.rs``, ADR-0011).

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
