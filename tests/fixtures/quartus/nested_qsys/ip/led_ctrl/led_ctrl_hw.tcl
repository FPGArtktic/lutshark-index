# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Platform Designer component description for led_ctrl (hand-written).

package require -exact qsys 16.1

set_module_property NAME led_ctrl
set_module_property VERSION 1.0
set_module_property DISPLAY_NAME "LED controller (fixture)"
set_module_property DESCRIPTION "Avalon-MM slave driving an LED conduit"
set_module_property GROUP "lutshark fixtures"
set_module_property AUTHOR "Mateusz Okulanis"
set_module_property EDITABLE false
set_module_property INTERNAL false

# Files
add_fileset QUARTUS_SYNTH QUARTUS_SYNTH "" ""
set_fileset_property QUARTUS_SYNTH TOP_LEVEL led_ctrl
add_fileset_file led_ctrl.v VERILOG PATH led_ctrl.v TOP_LEVEL_FILE

add_fileset SIM_VERILOG SIM_VERILOG "" ""
set_fileset_property SIM_VERILOG TOP_LEVEL led_ctrl
add_fileset_file led_ctrl.v VERILOG PATH led_ctrl.v

# Parameters
add_parameter LED_WIDTH INTEGER 8
set_parameter_property LED_WIDTH DISPLAY_NAME "LED width"
set_parameter_property LED_WIDTH ALLOWED_RANGES 1:32
set_parameter_property LED_WIDTH HDL_PARAMETER true

# Clock and reset
add_interface clock clock end
set_interface_property clock clockRate 0
add_interface_port clock clk clk Input 1

add_interface reset reset end
set_interface_property reset associatedClock clock
set_interface_property reset synchronousEdges DEASSERT
add_interface_port reset reset reset Input 1

# Avalon-MM slave
add_interface avs avalon end
set_interface_property avs addressUnits WORDS
set_interface_property avs associatedClock clock
set_interface_property avs associatedReset reset
set_interface_property avs readLatency 1
set_interface_property avs readWaitTime 0
set_interface_property avs writeWaitTime 0
add_interface_port avs avs_address address Input 2
add_interface_port avs avs_read read Input 1
add_interface_port avs avs_write write Input 1
add_interface_port avs avs_writedata writedata Input 32
add_interface_port avs avs_readdata readdata Output 32

# LED conduit, exported to the top level by the parent system
add_interface leds conduit end
set_interface_property leds associatedClock clock
set_interface_property leds associatedReset reset
add_interface_port leds coe_leds export Output LED_WIDTH
