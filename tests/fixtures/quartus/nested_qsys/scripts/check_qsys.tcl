# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Mateusz Okulanis
#
# Loads a .qsys file, validates it and prints its instances, exported
# interfaces and connections. Usage (from the project directory):
#   qsys-script --search-path='.,ip/led_ctrl,$' \
#       --cmd='set sys top_sys.qsys' --script=scripts/check_qsys.tcl

package require -exact qsys 18.0

load_system $sys
puts "SYSTEM $sys"
foreach inst [get_instances] {
    puts "  INSTANCE $inst kind=[get_instance_property $inst CLASS_NAME]"
}
foreach ifc [get_interfaces] {
    puts "  EXPORT $ifc = [get_interface_property $ifc EXPORT_OF]"
}
foreach conn [get_connections] {
    puts "  CONNECTION $conn"
}
validate_system
puts "  VALIDATION done"
