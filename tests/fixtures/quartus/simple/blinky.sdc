# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Timing constraints for the "simple" fixture.

set clk_period 20.000

create_clock -name clk_50 -period $clk_period [get_ports clk]
derive_clock_uncertainty

# Inputs: reset and both keys, constrained in a loop over port names.
foreach in_port {rst_n key[0] key[1]} {
    set_input_delay -clock clk_50 -max 3.0 [get_ports $in_port]
    set_input_delay -clock clk_50 -min 1.0 [get_ports $in_port]
}

# Outputs: every LED bit, built from an index loop.
for {set i 0} {$i < 10} {incr i} {
    set_output_delay -clock clk_50 2.0 [get_ports "led\[$i\]"]
}

# Keys are asynchronous push buttons; do not time them.
set_false_path -from [get_ports {key[*]}] -to [all_registers]
