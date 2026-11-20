<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis -->

# lutshark-index

🇵🇱 **Proudly developed in Poland**

A source-level cross-referencer for Intel/Altera Quartus FPGA projects,
in the spirit of Bootlin Elixir. It indexes a git repository and serves a
web UI that answers "what connects to what":

- top-level port -> every SDC/QSF line that constrains it (file:line);
- Verilog wire -> declaration, drivers, loads, instance connections and
  `include` sites;
- module/entity -> declaration and every instantiation;
- navigation through Platform Designer systems (`.qsys`, `.ip`,
  `_hw.tcl`).

The primary use case is **code audit for security evaluation**. Every
reference carries a confidence level (`Exact`, `Resolved`, `Heuristic`,
`Unresolved`) and every indexing run produces a coverage report.

lutshark-index is **not** a netlist or RTL viewer and does not do timing
analysis.

## Status

Early bootstrap. The data model, frontend boundary, web server and
authentication exist; the HDL frontends and the Tcl sandbox are stubs
that report every input file as skipped. No real Quartus project has
been indexed yet.

## Quick start

```sh
cargo run -p lutshark-web -- serve --config config/lutshark.example.toml
```

Then open <http://127.0.0.1:8080/>. See the documentation in `docs/`
(published on Read the Docs) for configuration, authentication and the
container image.

## Licence

lutshark-index is dual-licensed:

- **GNU Affero General Public License v3.0 only** (`AGPL-3.0-only`), see
  [`LICENSE`](LICENSE). If you run a modified version as a network
  service, you must offer its source code to the users of that service
  (AGPL section 13); the web UI links to the source of the running
  version for this reason.
- **Commercial licence**, see [`COMMERCIAL.md`](COMMERCIAL.md).

Contributions require a DCO sign-off and a signed CLA, see
[`CONTRIBUTING.md`](CONTRIBUTING.md) and [`CLA.md`](CLA.md).
