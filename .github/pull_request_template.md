<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis -->

## Problem

<!-- What is wrong or missing, and who is affected? Link the issue. -->

## Solution

<!-- What this series changes and why this approach. -->

## Audit invariants

- [ ] Every new or changed reference carries a confidence level; nothing
      heuristic is presented as exact.
- [ ] Every input file still appears in the coverage report; nothing is
      skipped silently.
- [ ] Repository content is only executed inside the Tcl sandbox; no new
      network access or external process.

## Testing

<!-- What you ran, on what input. New behaviour has tests; bug fixes have a
     regression test. -->

- [ ] `scripts/checkpatch.sh` passes
- [ ] `scripts/check-commit-msg.sh origin/main..HEAD` passes

## Documentation

- [ ] User-visible changes are documented in `docs/` in this series
- [ ] Architecture changes have an ADR in `docs/adr/`

## Licensing

- [ ] Every commit has `Signed-off-by:` (DCO 1.1)
- [ ] I have signed the CLA (`CLA.md`), or I am the copyright holder
- [ ] New dependencies are justified in the commit message and pass
      `cargo deny check`
