# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Generates fpga_sub.qsys: a nested subsystem with a system ID block and
# a switch input PIO behind an Avalon-MM bridge.
#
# Run from the hps_soc/ directory:
#   qsys-script --script=scripts/make_fpga_sub.tcl

package require -exact qsys 18.0
source scripts/spdx_header.tcl

create_system fpga_sub
set_project_property DEVICE_FAMILY {Cyclone V}
set_project_property DEVICE 5CSEBA6U23I7

add_instance clk_in altera_clock_bridge
set_instance_parameter_value clk_in EXPLICIT_CLOCK_RATE 50000000

add_instance rst_in altera_reset_bridge
set_instance_parameter_value rst_in ACTIVE_LOW_RESET 0
set_instance_parameter_value rst_in SYNCHRONOUS_EDGES deassert

add_instance mm_in altera_avalon_mm_bridge
set_instance_parameter_value mm_in DATA_WIDTH 32
set_instance_parameter_value mm_in ADDRESS_WIDTH 8
set_instance_parameter_value mm_in ADDRESS_UNITS SYMBOLS
set_instance_parameter_value mm_in MAX_BURST_SIZE 1

add_instance sysid altera_avalon_sysid_qsys
set_instance_parameter_value sysid id 0x4C55540A

add_instance sw_pio altera_avalon_pio
set_instance_parameter_value sw_pio width 4
set_instance_parameter_value sw_pio direction Input

foreach sink {rst_in.clk mm_in.clk sysid.clk sw_pio.clk} {
    add_connection clk_in.out_clk $sink
}
foreach sink {mm_in.reset sysid.reset sw_pio.reset} {
    add_connection rst_in.out_reset $sink
}

add_connection mm_in.m0 sysid.control_slave
set_connection_parameter_value mm_in.m0/sysid.control_slave baseAddress 0x00
add_connection mm_in.m0 sw_pio.s1
set_connection_parameter_value mm_in.m0/sw_pio.s1 baseAddress 0x10

set_interface_property clk   EXPORT_OF clk_in.in_clk
set_interface_property reset EXPORT_OF rst_in.in_reset
set_interface_property s0    EXPORT_OF mm_in.s0
set_interface_property sw    EXPORT_OF sw_pio.external_connection

save_system fpga_sub.qsys
add_spdx_header fpga_sub.qsys scripts/make_fpga_sub.tcl
