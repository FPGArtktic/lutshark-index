# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Generates periph_sub.qsys: a reusable peripheral subsystem with its
# own clock/reset bridges, an Avalon-MM bridge as the exported slave
# port, a PIO and an on-chip RAM.
#
# Run from the nested_qsys/ directory:
#   qsys-script --script=scripts/make_periph_sub.tcl

package require -exact qsys 18.0
source scripts/spdx_header.tcl

create_system periph_sub
set_project_property DEVICE_FAMILY {Cyclone V}
set_project_property DEVICE 5CEBA4F23C7

# Clock and reset entry points
add_instance clk_in altera_clock_bridge
set_instance_parameter_value clk_in EXPLICIT_CLOCK_RATE 50000000
set_instance_parameter_value clk_in NUM_CLOCK_OUTPUTS 1

add_instance rst_in altera_reset_bridge
set_instance_parameter_value rst_in ACTIVE_LOW_RESET 0
set_instance_parameter_value rst_in SYNCHRONOUS_EDGES deassert
set_instance_parameter_value rst_in NUM_RESET_OUTPUTS 1

# Avalon-MM slave entry point
add_instance mm_in altera_avalon_mm_bridge
set_instance_parameter_value mm_in DATA_WIDTH 32
set_instance_parameter_value mm_in SYMBOL_WIDTH 8
set_instance_parameter_value mm_in ADDRESS_WIDTH 14
set_instance_parameter_value mm_in ADDRESS_UNITS SYMBOLS
set_instance_parameter_value mm_in MAX_BURST_SIZE 1
set_instance_parameter_value mm_in PIPELINE_COMMAND 1
set_instance_parameter_value mm_in PIPELINE_RESPONSE 1

# Peripherals
add_instance gpio altera_avalon_pio
set_instance_parameter_value gpio width 8
set_instance_parameter_value gpio direction Output
set_instance_parameter_value gpio resetValue 0

add_instance ram altera_avalon_onchip_memory2
set_instance_parameter_value ram memorySize 4096
set_instance_parameter_value ram dataWidth 32
set_instance_parameter_value ram initMemContent 0

# Clocks
foreach sink {rst_in.clk mm_in.clk gpio.clk ram.clk1} {
    add_connection clk_in.out_clk $sink
}

# Resets
foreach sink {mm_in.reset gpio.reset ram.reset1} {
    add_connection rst_in.out_reset $sink
}

# Address map (byte addresses as seen from mm_in.m0)
add_connection mm_in.m0 ram.s1
set_connection_parameter_value mm_in.m0/ram.s1 baseAddress 0x0000
add_connection mm_in.m0 gpio.s1
set_connection_parameter_value mm_in.m0/gpio.s1 baseAddress 0x2000

# Exported interfaces
set_interface_property clk    EXPORT_OF clk_in.in_clk
set_interface_property reset  EXPORT_OF rst_in.in_reset
set_interface_property s0     EXPORT_OF mm_in.s0
set_interface_property gpio   EXPORT_OF gpio.external_connection

save_system periph_sub.qsys
add_spdx_header periph_sub.qsys scripts/make_periph_sub.tcl
