<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis -->

# Quartus test-fixture projects

Three small Intel Quartus Prime projects used as indexer input. They are
valid and representative, not functionally meaningful designs. Created
with Quartus Prime Lite 25.1std (`quartus_sh`, `qsys-script`).

| Directory      | Board / device                       | Main features |
|----------------|--------------------------------------|---------------|
| `simple/`      | DE10-Lite, MAX 10 `10M50DAF484C7G`   | pure Verilog, QSF pins, SDC loops |
| `nested_qsys/` | DE0-CV, Cyclone V `5CEBA4F23C7`      | nested Platform Designer systems, custom `_hw.tcl` |
| `hps_soc/`     | DE10-Nano, Cyclone V SoC `5CSEBA6U23I7` | HPS (`altera_hps`), DDR3/HPS I/O conduits, nested system |

All three projects pass a full Quartus Prime Lite 25.1std compilation
(synthesis, fit, assembler, timing analysis) with timing met; pin
locations are therefore accepted by the fitter. The HPS DDR3 locations
are the dedicated pins the fitter assigns for the DE10-Nano device.

## `simple/`

- `blinky_top.v`: ports `clk`, `rst_n`, `key[1:0]`, `led[9:0]`; two
  parameterised instances of `blink_div` (`u_div_slow`, `u_div_fast`);
  `generate for` block `g_pattern`.
- `defs.vh`: included with `` `include `` by both Verilog files; defines
  `` `CNT_WIDTH `` (used in a parameter override and a vector width).
- `blinky.qsf`: `set_global_assignment` (FAMILY, DEVICE,
  TOP_LEVEL_ENTITY, VERILOG_FILE, SDC_FILE), `set_location_assignment`
  for every port bit, `IO_STANDARD` per port and with wildcard (`led[*]`).
- `blinky.sdc`: `create_clock`, `derive_clock_uncertainty`, a `foreach`
  over port names, a `for` loop building `led[$i]`, and
  `set_false_path -from [get_ports {key[*]}]`.

Cross-references exercised: pin -> port -> net, `include` sites, macro
use, module -> two instantiation sites with different parameters, SDC
constraints reached only through loop variables and wildcards.

## `nested_qsys/`

- `periph_sub.qsys`: clock bridge, reset bridge, Avalon-MM bridge (the
  exported slave `s0`), PIO `gpio` (exported conduit), on-chip RAM.
- `top_sys.qsys`: `clock_source` `clk_0`, `altera_jtag_avalon_master`,
  `periph_sub` instantiated twice (`sub_a`, `sub_b`), and the custom
  component `led_ctrl_0`. Exports `clk`, `reset`, `leds`, `sub_a_gpio`,
  `sub_b_gpio`.
- `ip/led_ctrl/led_ctrl_hw.tcl` + `led_ctrl.v`: hand-written component
  (Avalon-MM slave `avs`, conduit `leds` mapped to port `coe_leds`).
- `nested_top.v`: instantiates `top_sys` and wires the exported
  signals (`leds_export`, `sub_a_gpio_export`, ...) to pins.
- `nested_top.qsf`: `QSYS_FILE top_sys.qsys` (only the top system;
  `periph_sub` is reached through nesting), `IP_SEARCH_PATHS "ip/**/*"`,
  pin and I/O standard assignments. `nested_top.sdc`: clocks incl.
  `altera_reserved_tck`, a `foreach` over bus names, wildcard paths.

Cross-references exercised: top pin -> HDL port -> `top_sys` export ->
instance interface -> nested system -> leaf component; custom
`_hw.tcl` interface -> HDL port of `led_ctrl.v`; one subsystem used by
two instances.

## `hps_soc/`

- `fpga_sub.qsys`: clock/reset/Avalon-MM bridges, `sysid`, input PIO
  `sw_pio` (exported as `sw`).
- `soc_system.qsys`: `clk_0`, `hps_0` (`altera_hps`; lightweight
  HPS-to-FPGA bridge only, UART0 and SDIO on HPS I/O, DDR3 geometry of
  the DE10-Nano: 32-bit DQ, 15 address bits), `led_pio` and
  `fpga_sub_0` both behind `hps_0.h2f_lw_axi_master`. Exports `memory`,
  `hps_io`, `led_pio`, `fpga_sub_sw`, `clk`, `reset`.
- `de10nano_top.v`: `HPS_DDR3_*`, `HPS_UART_*`, `HPS_SD_*` ports wired to
  the `memory_*` and `hps_io_hps_io_*` conduit signals.
- `de10nano_top.qsf`: FPGA pin locations; HPS DDR3 I/O standards and
  terminations (per bit for DQ, wildcards for address/bank).
  `de10nano_top.sdc`: clock, `foreach` with wildcards, false paths.

Cross-references exercised: HPS conduit -> top-level port -> QSF I/O
standard; AXI bridge -> Avalon slaves in a nested system.

## Regenerating

Every `.qsys` file is produced by the scripts in `<project>/scripts/`;
the SPDX header is inserted as XML comments after the `<?xml?>`
declaration (`scripts/spdx_header.tcl`); Platform Designer ignores them.
From the project directory:

```sh
# nested_qsys/
qsys-script --script=scripts/make_periph_sub.tcl
qsys-script --search-path='.,ip/led_ctrl,$' --script=scripts/make_top_sys.tcl
# hps_soc/
qsys-script --script=scripts/make_fpga_sub.tcl
qsys-script --search-path='.,$' --script=scripts/make_soc_system.tcl
```

Checks (`scripts/check_qsys.tcl` loads a system and lists instances,
exports and connections; `scripts/check_project.tcl` opens the Quartus
project and lists settings and pin locations). Run `check_project.tcl`
and any `qsys-generate` on a copy outside the repository, because
Quartus rewrites the `.qsf` and writes generated output:

```sh
qsys-script --search-path='.,ip/led_ctrl,$' --cmd='set sys top_sys.qsys' \
    --script=scripts/check_qsys.tcl
quartus_sh -t scripts/check_project.tcl
qsys-generate top_sys.qsys --synthesis=VERILOG --search-path='.,ip/led_ctrl,$' \
    --output-directory=/tmp/gen_top_sys
```

The `.qpf` and `.qsf` files are hand-written in Quartus syntax.

## Licence

All files here are our own work, licensed AGPL-3.0-only. The `.qsys`
files only reference Intel IP by name and parameter values; no Intel
IP output (generated `synthesis/` trees, `.sopcinfo`, `.qip`, Intel
`_hw.tcl` files, `db/`, `incremental_db/`, `output_files/`) is
included. Keep it that way when regenerating.
