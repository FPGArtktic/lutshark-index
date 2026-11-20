# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Sanity check for the "nested_qsys" fixture. Run on a COPY of the
# project directory (Quartus may rewrite the .qsf on close):
#   quartus_sh -t scripts/check_project.tcl

load_package project

project_open nested_top -revision nested_top

foreach name {FAMILY DEVICE TOP_LEVEL_ENTITY IP_SEARCH_PATHS SDC_FILE} {
    puts "$name = [get_global_assignment -name $name]"
}
foreach_in_collection a [get_all_global_assignments -name QSYS_FILE] {
    puts "QSYS_FILE = [lindex $a 2]"
}
foreach_in_collection a [get_all_assignments -type instance -name LOCATION] {
    puts "LOCATION [get_assignment_info $a -to] = [get_assignment_info $a -value]"
}

project_close
