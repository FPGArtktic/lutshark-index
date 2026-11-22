<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis -->

# lutshark-index

🇵🇱 **Proudly developed in Poland**

> **Licence TL;DR** (summary only; `LICENSE` and `COMMERCIAL.md` are
> binding)
>
> - **Free software under AGPL-3.0-only.** Use, study, modify and share
>   it, including commercially, as long as you keep it under the AGPL.
> - **Network use counts as distribution.** If you run a *modified*
>   version as a service for others, you must offer them its source code
>   (AGPL section 13). The built-in footer link to the source of the
>   running version does this; point `server.source_url` at your fork.
> - **Your designs stay yours.** The AGPL covers lutshark-index itself;
>   the projects you index are input data and do not become subject to
>   it. Running an unmodified copy internally needs nothing extra.
> - **Commercial licence** for anyone who cannot accept the AGPL (closed
>   modifications, embedding in proprietary products or services). Ask
>   the copyright holder, see `COMMERCIAL.md`.
> - **Free commercial licence** for non-commercial use by open-source
>   projects and universities worldwide, and by state administration,
>   military organisations and national security authorities belonging to
>   the Republic of Poland. This is the copyright holder's policy, not an
>   extra AGPL condition.
> - **Contributions** need a DCO `Signed-off-by` and a signed CLA, so the
>   project can keep offering both licences.

A source-level cross-referencer for Intel/Altera Quartus FPGA projects,
in the spirit of [Bootlin Elixir](https://elixir.bootlin.com/). Drop git
repositories into a directory and browse every tag, branch and commit in
a web UI that answers "what connects to what": which QSF/SDC lines
constrain a top-level port, where a module is declared and instantiated,
where a clock is created and used, and what changed between two releases.

The primary use case is **security evaluation**, in particular
**Common Criteria** evaluations of FPGA-based products. Every reference carries a confidence level (`exact`,
`resolved`, `heuristic`, `unresolved`) and every indexing run produces a
coverage report, so an auditor can tell a fact from a lead and knows what
was not looked at. lutshark-index is **not** a netlist or RTL viewer and
does not do timing analysis.

## Built for security evaluation (Common Criteria)

An evaluator reviewing an FPGA design has to show, with file and line,
how the implementation behaves: which pins a security-relevant signal
leaves on, which clocks and timing exceptions apply to it, where a module
is instantiated, and what changed between the evaluated version and the
next one. lutshark-index is designed to produce that evidence:

- **Implementation representation (ADV_IMP)**: browse and cite the
  exact source of the evaluated commit; every link names its file, line,
  commit and confidence.
- **Security architecture (ADV_ARC)**: follow ports, clocks and
  constraints across HDL and SDC/QSF to check domain separation and that
  interfaces such as debug or bridge signals cannot be bypassed.
- **Re-evaluation and patches**: compare any two versions, project-wide
  or per file, with the commits in between.
- **Trustworthy output**: a guess is never shown as a fact
  (`heuristic` and `unresolved` are labelled, with the reason), and the
  coverage report states what was not analysed.

- **Review comments like in a word processor**: the team discusses the
  code in threads on line ranges at a commit, with replies, resolve and
  reopen; every edit and deletion is kept with author and time.
- **Findings mapped to Common Criteria**: a thread becomes a finding with
  a verdict (pass, fail, inconclusive, n/a) and the CC components it is
  evidence for (`ADV_ARC.1`, `ADV_IMP.1`, ...). CC 3.1 R5 and CC:2022 are
  built in; certification bodies and labs add their own catalogues as
  files.
- **Reports for the evaluation technical report**: selected findings and
  threads with quoted code, full commit ids, verdicts per component and
  the discussion, as a PDF download, a print-ready page or Markdown.

## What it does

| | |
|---|---|
| **Browse like Elixir** | Every repository in `[repos] root` is a project. Switch between `latest`, branches, tags and recent commits in one click; open any commit by id. In a file, the version panel lists only the commits that changed it. |
| **Cross-references** | Every identifier is a link. Its page lists declarations and every referencing line, grouped by file and coloured by confidence. Opening a file from it marks all uses of the identifier with a bar and a ruler. |
| **Syntax colouring** | Verilog/SystemVerilog, VHDL, the Tcl-based Quartus files (SDC, QSF, QIP, `_hw.tcl`), Platform Designer XML and C/C++ (HLS, Nios II/V and HPS software). |
| **C and C++** | HLS sources and processor software next to the HDL: macros, types, enumerators and function definitions are declarations, calls link to them (heuristic, no preprocessor); C names never link to HDL names. |
| **Tcl sandbox** | SDC/QSF files are *executed* in an own sandboxed Tcl interpreter (no `tclsh`, no Quartus, allow-listed commands only). The *Evaluated* view shows each line as Quartus sees it: variables substituted, loops unrolled. Constraints become references to the ports of the top-level entity; `create_clock` declares clocks. |
| **Platform Designer** | `.qsys` systems (Standard and Pro) and IP-XACT `.ip` files are read as XML: instances link to their `_hw.tcl` component, sub-system or `.ip` file, connections and exports to the component's interface (with the base address of Avalon/AXI connections), `_hw.tcl` interface ports to the HDL port, and the HDL instantiation of a system and its generated `<export>_<signal>` ports back to the system. Quartus library IP that is not in the repository stays `unresolved`, with the reason. |
| **Compare versions** | Any two versions: commits in between (message, author, date), changed files with line counts, and per-file diffs side by side or unified, with colouring and links. |
| **Markdown and images** | READMEs and `.md` files rendered like on GitHub, safely: raw HTML shown as text, images of the repository shown, remote images never loaded, links kept inside the browser. Image files open as pictures. |
| **Builds and submodules** | Each Quartus project, Makefile file list and declared build is compiled on its own, so two boards with their own copy of a module never mix; git submodules are mounted from the project that holds their commit. |
| **Index completeness** | Per version (the coverage report), every file is `indexed`, `partial`, `skipped` or `failed`, with the reason. |
| **Review comments** | Threads on a line or line range at a commit, like comments in Word: replies, resolve/reopen, edit history, soft delete; nothing is ever removed. Shown on other versions only where the lines are unchanged, otherwise listed as *outdated*, never moved. Auditors and admins only. |
| **Findings (Common Criteria)** | **Mark as Common Criteria finding** on a thread: verdict pass/fail/inconclusive/n/a and CC components from built-in CC 3.1 R5 and CC:2022 catalogues or your own catalogue files. **CC findings** tab with counts per verdict and a filter per component; every classification is kept in the history. |
| **Reports** | Findings and threads of a project as a PDF typeset by lutshark (Typst, in process), a print-ready page or Markdown: tool version and commit, full commit id of every quoted range, whether the lines are unchanged in the latest version, verdicts per CC component. |
| **Secure by default** | No JavaScript, strict CSP; Argon2id passwords, login throttling, roles; HTTPS with TLS 1.3 and post-quantum key exchange (X25519MLKEM768); distroless non-root container with a read-only root file system and no network needs. |

### How an audit question is answered

```mermaid
flowchart LR
  A["blinky_top.v<br/>output led"] -- click the name --> B["Identifier page<br/>led"]
  B -- "click line 32" --> C["blinky.qsf?mark=led<br/>12 lines marked"]
  B -- "click line 19" --> D["blinky.sdc<br/>Evaluated tab"]
  D --> E["set_output_delay ... led[0]<br/>... led[9]"]
  classDef page fill:#e5f0fb,stroke:#1a73c8,color:#1d2329
  class A,B,C,D,E page
```

### How a commit is indexed

```mermaid
flowchart LR
  R[("repos root<br/>git repositories")] --> G["lutshark-git<br/>files of one commit"]
  G --> T["tcl frontend<br/>sandboxed Tcl:<br/>SDC QSF QIP _hw.tcl"]
  G --> Q["qsys frontend<br/>Platform Designer XML:<br/>.qsys .ip"]
  G --> V["vhdl frontend<br/>vhdl_lang analysis:<br/>drivers, readers"]
  G --> H["verilog frontend<br/>slang elaboration:<br/>drivers, readers"]
  G --> L["lexical frontend<br/>C/C++, other Tcl"]
  T --> K["link constraints to top-level ports;<br/>link Platform Designer<br/>components, interfaces, HDL ports"]
  Q --> K
  V --> K
  H --> K
  L --> K
  K --> S[("index per commit")]
  S --> W["web UI<br/>and /api/v1"]
  classDef done fill:#e5f0fb,stroke:#1a73c8,color:#1d2329
  classDef data fill:#e8f5ee,stroke:#1d8a4e,color:#1d2329
  classDef todo fill:#f8fafb,stroke:#8d97a1,color:#66707a,stroke-dasharray:4 3
  class G,T,Q,V,H,L,K,W done
  class R,S data
  class H todo
```

## Screenshots

More, with explanations, in the [user guide](docs/user/web-ui.rst) and
the [use cases](docs/user/use-cases.rst).

| Identifier page: a port and its constraints | All uses of `led` marked in the file |
|---|---|
| ![Identifier page of led with resolved QSF and SDC references](docs/_static/screenshots/ident-port.png) | ![blinky_top.v with the declaration and uses of led marked](docs/_static/screenshots/marked-lines.png) |
| **SDC evaluated in the Tcl sandbox** | **Source with syntax colouring** |
| ![Evaluated SDC with substituted variables and unrolled loops](docs/_static/screenshots/tcl-evaluated.png) | ![Verilog file with colouring and identifier links](docs/_static/screenshots/source-file.png) |
| **Version panel: branches, tags, commits** | **History of one file** |
| ![Version panel](docs/_static/screenshots/version-panel.png) | ![Version panel of a file: its own changes next to branches and tags](docs/_static/screenshots/compare-file-history.png) |
| **Comparing two tags** | **File diff, side by side** |
| ![Comparison of v1.0 and latest](docs/_static/screenshots/compare.png) | ![Side-by-side diff](docs/_static/screenshots/diff-split.png) |
| **A clock and its users (night theme)** | **Unified diff (night theme)** |
| ![Identifier page of clk_50](docs/_static/screenshots/ident-clock.png) | ![Unified diff](docs/_static/screenshots/diff-unified.png) |
| **Markdown rendered like on GitHub** | **QSF of an HPS design, evaluated** |
| ![Rendered README](docs/_static/screenshots/markdown.png) | ![Evaluated QSF with 313 commands](docs/_static/screenshots/qsf-evaluated.png) |
| **Review comments on a line range** | **All comments of a project** |
| ![Thread with replies below the commented line](docs/_static/screenshots/comments-file.png) | ![Comment list with open and resolved threads](docs/_static/screenshots/comments-list.png) |
| **A finding: verdict and CC components** | **Classifying a thread** |
| ![Thread marked as a failed finding for ADV_ARC.1 and ADV_IMP.1](docs/_static/screenshots/finding-thread.png) | ![Form with verdicts and CC 3.1 R5 components](docs/_static/screenshots/finding-form.png) |
| **Report for the evaluation (print page)** | **Choosing what goes into a report** |
| ![Printable report with verdict summary and components](docs/_static/screenshots/report-html.png) | ![Report selection form](docs/_static/screenshots/report-form.png) |
| **Platform Designer system, instances and exports linked** | **An interface: `_hw.tcl` component, system export, Verilog top** |
| ![top_sys.qsys with colouring, led_ctrl_0 marked](docs/_static/screenshots/qsys-source.png) | ![Identifier page of the leds interface](docs/_static/screenshots/qsys-ident.png) |
| **C next to the HDL (neorv32 UART driver)** | **A C function and its callers** |
| ![C source with syntax colouring](docs/_static/screenshots/c-source.png) | ![Identifier page of a C function](docs/_static/screenshots/c-ident.png) |
| **Symbol search** | **Index completeness of a version** |
| ![Search results](docs/_static/screenshots/search.png) | ![Index completeness of one version](docs/_static/screenshots/coverage-report.png) |
| **Projects** | **Login (local users)** |
| ![Project list](docs/_static/screenshots/projects.png) | ![Login page](docs/_static/screenshots/login.png) |

## Status

Working today: browsing, syntax colouring, the VHDL frontend (analysis
with `vhdl_lang` and the IEEE libraries: names `resolved` by VHDL rules,
drivers, readers and port connections told apart), the Verilog and
SystemVerilog frontend (elaboration with slang, the same kinds of links),
the lexical cross-reference index for C/C++ (Elixir-style: declarations
by pattern, references by name, always `heuristic` or `unresolved`), the
Tcl sandbox
with constraint and clock references, Platform Designer navigation
(`.qsys`, `.ip`, `_hw.tcl` down to the HDL port), comparing versions, the Markdown viewer, coverage reports,
review comments, findings tagged with Common Criteria components,
reports as PDF, Markdown and print-ready HTML,
a persistent SQLite store with automatic schema migrations,
authentication, HTTPS and the container image. It is tested on the
bundled Quartus fixtures (`tests/fixtures/quartus/`: plain Verilog,
nested Platform Designer systems, Cyclone V HPS; all compile in Quartus
Prime Lite 25.1) and on several public Quartus repositories.

HDL is compiled per build: per Quartus project from the QSF/QIP file
lists, with their libraries, include paths and macros (ADR-0014); per
Makefile from its Verilog file lists, read as text and never run; and per
build an administrator declares in the configuration for what only
running the build system would reveal (ADR-0016). A line that links to
different declarations in different builds names its builds. Files of no
build are separated per board directory. Git submodules are indexed when
the repositories directory holds their commit (ADR-0015). Names from the
Synopsys VHDL packages (`std_logic_unsigned` and similar) stay
unresolved: their licence is not compatible, so they are not shipped
(ADR-0013).

## Install

Step by step, from a bare Linux host to a running server with login and
roles: [docs/admin/installation.rst](docs/admin/installation.rst). In
short:

```sh
LUTSHARK_BUILD_COMMIT="$(git rev-parse HEAD)" docker compose build
mkdir -p repos && git clone --mirror <your-repo-url> repos/<name>.git
docker compose up -d
printf '%s\n' 'a long passphrase' | docker compose exec -T lutshark \
    lutshark user --config /etc/lutshark/lutshark.toml add admin --role admin
```

There is no default account or password; the first administrator is
created as above. Use HTTPS for access from other machines.

## Try the demo

One command builds the container image, downloads a few public Quartus
projects and starts lutshark-index on <http://127.0.0.1:8080/> (podman or
docker, git and curl are needed):

```sh
git clone https://github.com/FPGArtktic/lutshark-index && cd lutshark-index
scripts/demo.sh            # build, prepare repositories, start
scripts/demo.sh stop       # stop the demo
scripts/demo.sh clean      # also delete the index and the downloaded repositories
```

The demo indexes:

| Project | What it shows |
|---|---|
| `demo-blinky` | a small DE10-Lite design with three tags: version switching, comparisons, file history, clocks and constraints resolved to ports |
| `lutshark-index` | this repository: its test fixtures are three Quartus projects (plain Verilog, nested Platform Designer systems, Cyclone V HPS) |
| [verilog-ethernet](https://github.com/alexforencich/verilog-ethernet) | a large Verilog code base |
| [neorv32-setups](https://github.com/stnolting/neorv32-setups) | VHDL processor setups for several boards, Platform Designer components |
| [neorv32](https://github.com/stnolting/neorv32) | the RISC-V processor itself: VHDL core and its C software library, linked by the C/C++ index |
| [fpga-partial-reconfig](https://github.com/intel/fpga-partial-reconfig) | Intel partial-reconfiguration reference designs |
| [arrow-sockit-ghrd](https://github.com/arrow-socfpga/arrow-sockit-ghrd) | a Cyclone V SoC golden hardware reference design |
| [VHDL-SDRAM-Controller-for-DE10-Lite](https://github.com/jmueller209/VHDL-SDRAM-Controller-for-DE10-Lite-FPGA-Board) | VHDL with SDC/QSF constraints |

The first indexing takes a few minutes. The index is kept in a volume, so
later starts are immediate. Downloading happens on your machine when the
script runs; the server only reads the repositories, mounted read-only,
and the port is published on `127.0.0.1` only (no login, every visitor
is an auditor). `PORT=9000 scripts/demo.sh` uses another port;
`IMAGE=ghcr.io/fpgartktic/lutshark-index:edge SKIP_BUILD=1 scripts/demo.sh`
uses the published image instead of building one. The upstream projects
keep their own licences.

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
.venv/bin/sphinx-build -W -b html docs docs/_build/html   # needs Graphviz (dot)
```

## Author

lutshark-index is written and maintained by **Mateusz Okulanis**
(<FPGArtktic@outlook.com>), who is also the copyright holder and grants
the commercial licence.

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
