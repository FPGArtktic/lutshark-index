<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis -->

# Demo material

Used by `scripts/demo.sh` (see the "Try the demo" section of the
top-level README).

- `lutshark-demo.toml`: server configuration of the demo container.
- `demo-blinky/*.patch`: the history of `demo-blinky`, a small Quartus
  project written for this repository (DE10-Lite, three commits tagged
  `v1.0`, `v1.1`, `v1.2`). The script replays the patches with
  `git am`, so the demo shows real version switching, comparisons and
  file history. The patches and the files they create are part of
  lutshark-index and licensed under AGPL-3.0-only, like the rest of the
  repository.

The other demo projects are downloaded from their upstream repositories
when the script runs; they are not part of lutshark-index and keep their
own licences.
