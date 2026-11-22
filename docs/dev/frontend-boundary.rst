.. SPDX-License-Identifier: AGPL-3.0-only
.. SPDX-FileCopyrightText: 2026 Mateusz Okulanis

Frontend boundary
=================

Frontends implement ``lutshark_model::Frontend``:

.. code-block:: rust

   pub trait Frontend: Send + Sync {
       fn info(&self) -> FrontendInfo;
       fn accepts(&self, path: &RepoPath) -> bool;
       fn index(&self, input: &FrontendInput) -> Result<FrontendOutput, FrontendError>;
   }

Rules
-----

* A frontend does no I/O of its own; it receives file contents as bytes in
  ``FrontendInput``. Bytes are not guaranteed to be UTF-8.
* Problems with individual files go into the coverage report
  (``failed`` or ``partial`` with a reason). ``FrontendError`` is only for
  failures of the whole run, for example a helper process that cannot start.
* Output must pass ``FrontendOutput::validate(&input)``.
* No backend-specific type crosses the crate boundary. A backend running as
  a separate process (for example slang, ADR-0003) emits the same schema as
  JSON.
* A backend dependency lives only in its frontend crate, behind a Cargo
  feature.

JSON schema
-----------

``FrontendOutput`` serialises as follows (abridged):

.. code-block:: json

   {
     "frontend": {"name": "hdl-verilog", "version": "0.1.0"},
     "commit": "0123456789abcdef0123456789abcdef01234567",
     "symbols": [{
       "id": "verilog:port:top.clk",
       "name": "clk",
       "kind": "port",
       "language": "verilog",
       "location": {"path": "rtl/top.v", "start": {"line": 3, "column": 1}},
       "parent": "verilog:module:top",
       "provenance": {"frontend": "hdl-verilog", "frontend_version": "0.1.0",
                      "commit": "0123456789abcdef0123456789abcdef01234567"}
     }],
     "references": [{
       "kind": "constraint",
       "location": {"path": "top.sdc", "start": {"line": 2, "column": 1}},
       "target": {"type": "unresolved", "name": "*rx_sync*"},
       "confidence": "unresolved",
       "detail": "set_false_path",
       "provenance": {"...": "..."}
     }],
     "coverage": {"entries": [
       {"path": "rtl/top.v", "language": "verilog", "status": "indexed"},
       {"path": "top.sdc", "language": "sdc", "status": "partial",
        "reason": "wildcard pattern not resolved"}
     ]}
   }

Deserialisation validates paths (relative, no ``..``), commit ids (full 40
or 64 lowercase hex digits) and positions (1-based), so a misbehaving
out-of-process backend cannot inject an escaping path.

Enumerations
------------

``kind`` (symbol)
   ``module``, ``interface``, ``package``, ``entity``, ``architecture``,
   ``port``, ``net``, ``variable``, ``parameter``, ``instance``,
   ``function``, ``macro``, ``type``, ``clock``, ``pin`` (a device pin named
   by ``set_location_assignment``), ``qsys_system``, ``qsys_component``,
   ``qsys_interface``.
``kind`` (reference)
   ``instantiation``, ``drive``, ``read``, ``port_connection``,
   ``include``, ``constraint``, ``export``, ``use``.
``confidence``
   ``exact``, ``resolved``, ``heuristic``, ``unresolved``.
``language``
   ``verilog``, ``system_verilog``, ``vhdl``, ``sdc``, ``qsf``, ``qip``,
   ``hw_tcl``, ``tcl``, ``qsys``, ``ip``.
