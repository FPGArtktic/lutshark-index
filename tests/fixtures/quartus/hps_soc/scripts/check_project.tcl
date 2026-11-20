# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Sanity check for the "hps_soc" fixture. Run on a COPY of the project
# directory (Quartus may rewrite the .qsf on close):
#
#   cp -r hps_soc /tmp/hps_soc && cd /tmp/hps_soc
#   quartus_sh -t scripts/check_project.tcl
#
# Opens the project, prints the global settings and every pin location.

load_package project

project_open de10nano_top -revision de10nano_top

foreach name {FAMILY DEVICE TOP_LEVEL_ENTITY SDC_FILE QSYS_FILE} {
    puts "$name = [get_global_assignment -name $name]"
}
foreach_in_collection a [get_all_global_assignments -name VERILOG_FILE] {
    puts "VERILOG_FILE = [lindex $a 2]"
}
foreach_in_collection a [get_all_assignments -type instance -name LOCATION] {
    puts "LOCATION [get_assignment_info $a -to] = [get_assignment_info $a -value]"
}

foreach name {IO_STANDARD INPUT_TERMINATION OUTPUT_TERMINATION} {
    set n 0
    foreach_in_collection a [get_all_assignments -type instance -name $name] { incr n }
    puts "$name: $n instance assignments"
}

project_close
