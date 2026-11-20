# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Generates soc_system.qsys for the Terasic DE10-Nano (Cyclone V SoC
# 5CSEBA6U23I7): clock source, HPS with the lightweight HPS-to-FPGA
# bridge, an LED PIO and the nested fpga_sub subsystem, both behind the
# lightweight bridge. DDR3 and HPS I/O conduits are exported.
#
# Run from the hps_soc/ directory AFTER make_fpga_sub.tcl:
#   qsys-script --search-path='.,$' --script=scripts/make_soc_system.tcl

package require -exact qsys 18.0
source scripts/spdx_header.tcl

create_system soc_system
set_project_property DEVICE_FAMILY {Cyclone V}
set_project_property DEVICE 5CSEBA6U23I7

add_instance clk_0 clock_source
set_instance_parameter_value clk_0 clockFrequency 50000000
set_instance_parameter_value clk_0 clockFrequencyKnown true
set_instance_parameter_value clk_0 resetSynchronousEdges NONE

# Hard processor system: only the lightweight HPS-to-FPGA bridge.
add_instance hps_0 altera_hps
set_instance_parameter_value hps_0 hps_device_family {Cyclone V}
set_instance_parameter_value hps_0 MPU_EVENTS_Enable false
set_instance_parameter_value hps_0 GP_Enable false
set_instance_parameter_value hps_0 S2F_Width 0
set_instance_parameter_value hps_0 F2S_Width 0
set_instance_parameter_value hps_0 LWH2F_Enable true
set_instance_parameter_value hps_0 F2SDRAM_Type {}
set_instance_parameter_value hps_0 F2SDRAM_Width {}
# DDR3 geometry of the DE10-Nano (2 x 16-bit devices, 1 GB); timing
# parameters keep the IP defaults.
set_instance_parameter_value hps_0 MEM_CLK_FREQ 400.0
set_instance_parameter_value hps_0 MEM_DQ_WIDTH 32
set_instance_parameter_value hps_0 MEM_ROW_ADDR_WIDTH 15
set_instance_parameter_value hps_0 MEM_COL_ADDR_WIDTH 10
set_instance_parameter_value hps_0 MEM_RTT_NOM {RZQ/6}
set_instance_parameter_value hps_0 MEM_DRV_STR {RZQ/7}
# HPS peripherals routed to dedicated HPS I/O pins
set_instance_parameter_value hps_0 UART0_PinMuxing {HPS I/O Set 0}
set_instance_parameter_value hps_0 UART0_Mode {No Flow Control}
set_instance_parameter_value hps_0 SDIO_PinMuxing {HPS I/O Set 0}
set_instance_parameter_value hps_0 SDIO_Mode {4-bit Data}

add_instance led_pio altera_avalon_pio
set_instance_parameter_value led_pio width 8
set_instance_parameter_value led_pio direction Output
set_instance_parameter_value led_pio resetValue 0

# Nested subsystem (fpga_sub.qsys)
add_instance fpga_sub_0 fpga_sub

# Clocks
foreach sink {hps_0.h2f_lw_axi_clock led_pio.clk fpga_sub_0.clk} {
    add_connection clk_0.clk $sink
}

# Resets: board reset and HPS-to-FPGA cold reset
foreach sink {led_pio.reset fpga_sub_0.reset} {
    add_connection clk_0.clk_reset $sink
    add_connection hps_0.h2f_reset $sink
}

# Lightweight bridge address map
add_connection hps_0.h2f_lw_axi_master led_pio.s1
set_connection_parameter_value hps_0.h2f_lw_axi_master/led_pio.s1 baseAddress 0x00003000
add_connection hps_0.h2f_lw_axi_master fpga_sub_0.s0
set_connection_parameter_value hps_0.h2f_lw_axi_master/fpga_sub_0.s0 baseAddress 0x00010000

# Exported interfaces
set_interface_property clk         EXPORT_OF clk_0.clk_in
set_interface_property reset       EXPORT_OF clk_0.clk_in_reset
set_interface_property memory      EXPORT_OF hps_0.memory
set_interface_property hps_io      EXPORT_OF hps_0.hps_io
set_interface_property led_pio     EXPORT_OF led_pio.external_connection
set_interface_property fpga_sub_sw EXPORT_OF fpga_sub_0.sw

save_system soc_system.qsys
add_spdx_header soc_system.qsys scripts/make_soc_system.tcl
