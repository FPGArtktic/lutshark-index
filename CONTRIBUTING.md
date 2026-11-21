<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis -->

# Contributing to lutshark-index

Thank you for your interest in lutshark-index, a source-level
cross-referencer for Intel/Altera Quartus FPGA projects. Its main purpose
is code audit for security evaluation, so **correctness and traceability
of every change matter more than speed**.

This document is the short version. The authoritative process is in
`docs/process/` (published on Read the Docs). If the two disagree,
`docs/process/` wins and this file must be fixed.

---

## 1. Before you start

1. **Read the licence terms (section 2).** No contribution is merged
   without a DCO sign-off on every commit and a signed CLA.
2. **Open an issue first** for anything larger than a typo or an obvious
   bug fix. Describe the problem, not only the solution. Changes to
   architecture, the frontend boundary, the Tcl sandbox, authentication or
   the index data model require an ADR (`docs/adr/`).
3. **Security vulnerabilities are NOT reported in public issues.** Follow
   `SECURITY.md`.

## 2. Licensing, DCO and CLA

lutshark-index is **dual-licensed**:

- publicly under the **GNU Affero General Public License v3.0 only**
  (`AGPL-3.0-only`, see `LICENSE`);
- under a **commercial licence** offered by the copyright holder
  (see `COMMERCIAL.md`).

To keep dual licensing possible, every contribution needs both:

### 2.1 Developer Certificate of Origin (DCO 1.1)

Each commit must carry a sign-off line matching the commit author:

```
Signed-off-by: Jane Doe <jane@example.org>
```

Add it with `git commit -s`. By signing off you certify the DCO 1.1
(<https://developercertificate.org/>): you wrote the change or have the
right to submit it under the project licence. Pseudonymous or anonymous
sign-offs are not accepted.

### 2.2 Contributor Licence Agreement (CLA)

Before your first pull request is merged you must sign the project CLA
(`CLA.md`). It grants the copyright holder the right to distribute your
contribution under the commercial licence in addition to AGPL-3.0. You
keep the copyright to your work. If your employer has rights to what you
create, you need its permission to contribute, or the employer signs the
corporate CLA (see `CLA.md`, section 5).

### 2.3 Third-party code and dependencies

- Do not copy code from other projects without stating its origin and
  licence in the commit message. Code under GPL, LGPL or AGPL cannot be
  accepted, because it would block the commercial licence.
- New Rust dependencies must pass `cargo deny check`. Allowed licences:
  MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0,
  MPL-2.0. Justify every new dependency in the commit message (purpose,
  alternatives considered, licence).
- HDL test fixtures must be your own work or under a compatible licence.
  Never add proprietary IP cores or vendor-generated files.

### 2.4 SPDX headers

Every new file starts with a licence identifier and copyright line:

```rust
// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 <copyright holder>
```

Use `#` for TOML/YAML/shell/Python, `..` for reStructuredText,
`<!-- -->` for Markdown and `/* */` for CSS. `scripts/checkpatch.sh
headers` also checks `Containerfile`, `MAINTAINERS` and `.txt` files.

## 3. Development setup

Requirements: Rust stable (see `rust-toolchain.toml`), Python 3 for the
documentation, optionally Podman or Docker for the container image.

```sh
cargo build --workspace
cargo run -p lutshark-web -- serve --config config/lutshark.example.toml
```

Documentation:

```sh
python3 -m venv .venv && .venv/bin/pip install -r docs/requirements.txt
.venv/bin/sphinx-build -W -b html docs docs/_build/html
```

## 4. Mandatory checks

Run before every submission. CI runs the same checks and a failing check
blocks the merge.

```sh
scripts/checkpatch.sh            # runs all of the following
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny --all-features check
sphinx-build -W -b html docs docs/_build/html
shellcheck scripts/*.sh
scripts/check-commit-msg.sh origin/main..HEAD
```

## 5. Coding rules (summary)

Full rules: `docs/process/coding-style.rst`.

- `rustfmt` output is final.
- Clippy `pedantic` is enabled; every `#[allow(...)]` needs a comment
  explaining why.
- `unsafe` code is forbidden. Lifting this requires an ADR.
- No `unwrap()`, `expect()` or `panic!` outside tests; use typed errors.
- Every public item has a doc comment; every module starts with `//!`
  describing its responsibility and invariants.
- **Audit invariants**, never violated:
  - every reference carries a confidence level (`Exact`, `Resolved`,
    `Heuristic`, `Unresolved`), and a heuristic result is never presented
    as exact;
  - every indexing run produces a complete coverage report; silently
    skipped input is a bug;
  - repository content (SDC, Tcl, QSF, `_hw.tcl`) is executed only inside
    the sandboxed Tcl interpreter, without network access.
- Every bug fix includes a regression test.
- User-visible changes include documentation changes in the same series.

## 6. Commits

One logical change per commit. Every commit must build and pass tests on
its own, so that `git bisect` works.

Format:

```
<subsystem>: <imperative summary, max 72 characters, no period>

Explain why the change is needed and what problem it solves.
Describe user-visible effects and limitations. Wrap at 72 columns.

Fixes: 1234567890ab ("store: add snapshot lookup by commit")
Link: https://github.com/FPGArtktic/lutshark-index/issues/42
Signed-off-by: Jane Doe <jane@example.org>
```

- `<subsystem>` is the crate name without the `lutshark-` prefix
  (`model`, `hdl-verilog`, `hdl-vhdl`, `lexical`, `qsys`, `pdf`, `tcl`, `git`, `store`, `auth`, `web`) or
  one of `docs`, `ci`, `build`, `container`. See `MAINTAINERS`. A change
  that must touch two subsystems at once is written `auth, web: ...`.
- Use `Fixes:` with a 12-character hash for bug fixes.
- AI-assisted changes are allowed, but the human submitter signs off,
  reviews every line and is fully responsible for the change. Mark the
  assistance with an `Assisted-by:`, `Co-developed-by:` or
  `Co-Authored-By:` trailer.

## 7. Pull requests and review

1. Fork, create a topic branch from `main`, keep it rebased on `main`.
2. Fill in the pull request template: problem, solution, testing done,
   documentation updated, CLA signed.
3. Keep series small and focused. Split refactoring from behaviour
   changes.
4. Reviewers are assigned according to `MAINTAINERS`. A change needs
   approval from at least one maintainer of every affected subsystem.
   Changes to `lutshark-tcl` (sandbox) and `lutshark-auth` need two
   approvals.
5. Answer every review comment, either with a change or with a reasoned
   reply. Do not resolve threads opened by reviewers yourself.
6. Address review feedback with new commits during review; squash them
   into the logical commits before merge. Force-pushing your own topic
   branch for this is expected; `main` and other shared branches are
   never force-pushed.
7. Maintainers merge. Published history on `main` is never rewritten.

Review tags used in discussion, following kernel conventions:
`Reviewed-by:`, `Acked-by:`, `Tested-by:`, `Reported-by:`.

## 8. Documentation

Documentation is written in reStructuredText and built with Sphinx with
warnings treated as errors. Read `docs/process/documentation-guide.rst`.

## 9. Conduct

Be precise, technical and respectful. Criticise code, not people.
Maintainers may remove comments or contributions that violate this rule.
