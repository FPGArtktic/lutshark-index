# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Sanity check for the "simple" fixture. Run on a COPY of the project
# directory (Quartus may rewrite the .qsf on close):
#
#   cp -r simple /tmp/simple && cd /tmp/simple
#   quartus_sh -t scripts/check_project.tcl
#
# Opens the project, prints the global settings and every pin location.

load_package project

project_open blinky -revision blinky

foreach name {FAMILY DEVICE TOP_LEVEL_ENTITY SDC_FILE} {
    puts "$name = [get_global_assignment -name $name]"
}
foreach_in_collection a [get_all_global_assignments -name VERILOG_FILE] {
    puts "VERILOG_FILE = [lindex $a 2]"
}
foreach_in_collection a [get_all_assignments -type instance -name LOCATION] {
    puts "LOCATION [get_assignment_info $a -to] = [get_assignment_info $a -value]"
}

project_close
