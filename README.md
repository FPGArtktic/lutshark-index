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

Early bootstrap. In place:

- data model and frontend boundary with confidence levels, provenance
  and per-file coverage reports;
- web UI (day/night themes, no JavaScript, strict CSP) and JSON API
  under `/api/v1/`;
- authentication: anonymous mode or local users with Argon2id hashes
  (RFC 9106 parameters), server-side sessions, role-based permissions
  and failed-login lockouts;
- HTTPS with TLS 1.3 and hybrid post-quantum key exchange
  (X25519MLKEM768) via rustls and aws-lc-rs;
- container image (distroless, non-root, read-only root file system).

The HDL frontends and the Tcl sandbox are stubs that report every input
file as skipped. No real Quartus project has been indexed yet.

## Quick start

```sh
cargo run -p lutshark-web -- serve --config config/lutshark.example.toml
```

Then open <http://127.0.0.1:8080/>. Validate a configuration with
`lutshark check-config --config <file>`; create a password hash with
`printf '%s\n' 'a long passphrase' | lutshark hash-password`.

Documentation (Sphinx, published on Read the Docs) lives in `docs/`:
user guide, administration (configuration, authentication, HTTPS,
container), developer guide, contribution process and ADRs. Build it
locally with:

```sh
python3 -m venv .venv && .venv/bin/pip install -r docs/requirements.txt
.venv/bin/sphinx-build -W -b html docs docs/_build/html
```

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
