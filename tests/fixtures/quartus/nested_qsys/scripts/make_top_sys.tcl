# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Generates top_sys.qsys: clock source, JTAG-to-Avalon master, two
# instances of the periph_sub subsystem and the custom led_ctrl
# component from ip/led_ctrl/.
#
# Run from the nested_qsys/ directory AFTER make_periph_sub.tcl:
#   qsys-script --search-path='.,ip/led_ctrl,$' --script=scripts/make_top_sys.tcl

package require -exact qsys 18.0
source scripts/spdx_header.tcl

create_system top_sys
set_project_property DEVICE_FAMILY {Cyclone V}
set_project_property DEVICE 5CEBA4F23C7

add_instance clk_0 clock_source
set_instance_parameter_value clk_0 clockFrequency 50000000
set_instance_parameter_value clk_0 clockFrequencyKnown true
set_instance_parameter_value clk_0 resetSynchronousEdges NONE

add_instance jtag_master altera_jtag_avalon_master

# Nested subsystem, instantiated twice
add_instance sub_a periph_sub
add_instance sub_b periph_sub

# Custom component (ip/led_ctrl/led_ctrl_hw.tcl)
add_instance led_ctrl_0 led_ctrl
set_instance_parameter_value led_ctrl_0 LED_WIDTH 8

# Clocks and resets
foreach {clk_sink rst_sink} {
    jtag_master.clk jtag_master.clk_reset
    sub_a.clk       sub_a.reset
    sub_b.clk       sub_b.reset
    led_ctrl_0.clock led_ctrl_0.reset
} {
    add_connection clk_0.clk       $clk_sink
    add_connection clk_0.clk_reset $rst_sink
}

# Address map seen by the JTAG master
add_connection jtag_master.master sub_a.s0
set_connection_parameter_value jtag_master.master/sub_a.s0 baseAddress 0x00000
add_connection jtag_master.master sub_b.s0
set_connection_parameter_value jtag_master.master/sub_b.s0 baseAddress 0x10000
add_connection jtag_master.master led_ctrl_0.avs
set_connection_parameter_value jtag_master.master/led_ctrl_0.avs baseAddress 0x20000

# Exported interfaces (become ports of top_sys)
set_interface_property clk        EXPORT_OF clk_0.clk_in
set_interface_property reset      EXPORT_OF clk_0.clk_in_reset
set_interface_property sub_a_gpio EXPORT_OF sub_a.gpio
set_interface_property sub_b_gpio EXPORT_OF sub_b.gpio
set_interface_property leds       EXPORT_OF led_ctrl_0.leds

save_system top_sys.qsys
add_spdx_header top_sys.qsys scripts/make_top_sys.tcl
