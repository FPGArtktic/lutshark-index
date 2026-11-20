# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Timing constraints for the "nested_qsys" fixture.

create_clock -name clock_50 -period 20.000 [get_ports clock_50]

# JTAG clock used by the JTAG-to-Avalon master inside top_sys.
create_clock -name altera_reserved_tck -period 40.000 [get_ports altera_reserved_tck]
set_clock_groups -asynchronous -group [get_clocks altera_reserved_tck]

derive_pll_clocks
derive_clock_uncertainty

# Asynchronous inputs and slow outputs.
set_false_path -from [get_ports {key[*] sw[*]}]
foreach out_bus {ledr gpio0} {
    set_output_delay -clock clock_50 2.000 [get_ports "${out_bus}\[*\]"]
}
set_false_path -to [get_ports {ledr[*]}]
