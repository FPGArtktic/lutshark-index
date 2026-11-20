# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Timing constraints for the "hps_soc" fixture. HPS DDR3 timing comes
# from the SDC files that Platform Designer generates for hps_0.

create_clock -name fpga_clk1_50 -period 20.000 [get_ports FPGA_CLK1_50]

derive_pll_clocks
derive_clock_uncertainty

# Keys and switches are asynchronous.
foreach grp {KEY SW} {
    set_false_path -from [get_ports "${grp}\[*\]"] -to *
}

# LEDs: loose output delay, then cut.
set_output_delay -clock fpga_clk1_50 2.000 [get_ports {LED[*]}]
set_false_path -from * -to [get_ports {LED[*]}]

# HPS dedicated I/O is timed by the HPS itself.
set_false_path -from * -to [get_ports {HPS_UART_TX HPS_SD_CLK}]
set_false_path -from [get_ports {HPS_UART_RX HPS_SD_CMD HPS_SD_DATA[*]}] -to *
