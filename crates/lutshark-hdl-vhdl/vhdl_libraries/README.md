<!--
SPDX-License-Identifier: AGPL-3.0-only
SPDX-FileCopyrightText: 2026 Mateusz Okulanis
This README only; the VHDL files keep their own licences (below).
-->

# VHDL standard libraries for the VHDL frontend

`vhdl_lang` analyses a design only together with the libraries it uses:
without `std.standard` it cannot analyse anything, without `ieee` every
`std_logic` stays unresolved. These files are those libraries, taken
unmodified from rust_hdl tag `v0.88.0` (`vhdl_libraries/`), the release
of the `vhdl_lang` crate this frontend uses.

| Directory | Library | Licence | Origin |
|---|---|---|---|
| `std/` | `std` (`standard`, `textio`, `env`) | MPL-2.0, `std/LICENSE-MPL-2.0` | rust_hdl, declarations as defined by IEEE 1076-2008 |
| `ieee2008/` | `ieee` | Apache-2.0, `ieee2008/LICENSE-APACHE-2.0` | IEEE P1076 working group packages (see `ieee2008/README.ieee`) |

Not included, although rust_hdl ships them. Packages whose licence is
not compatible with AGPL-3.0 and the commercial licence are never
shipped (owner decision, 2026-11-22):

* `synopsys/` (`std_logic_arith`, `std_logic_unsigned`, `std_logic_signed`,
  `std_logic_misc`): Synopsys copyright with its own permission notice,
  not one of the licences allowed in `deny.toml`. Designs that `use ieee.std_logic_unsigned.all` get unresolved
  references for those names, reported in the index, never hidden.
* `vital2000/`: IEEE 1076.4 packages without a licence statement in the
  files.

The container image installs this directory read-only as
`/usr/share/lutshark/vhdl_libraries`; see ADR-0013.
