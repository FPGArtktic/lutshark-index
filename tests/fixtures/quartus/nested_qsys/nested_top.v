// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis
//
// Top level of the "nested_qsys" fixture (Terasic DE0-CV, Cyclone V).
// Instantiates the Platform Designer system top_sys and wires its
// exported conduits to board pins.

module nested_top (
    input  wire        clock_50,
    input  wire [1:0]  key,
    input  wire [1:0]  sw,
    output wire [9:0]  ledr,
    output wire [15:0] gpio0
);

    wire [7:0] led_bus;
    wire [7:0] gpio_a;
    wire [7:0] gpio_b;

    top_sys u_top_sys (
        .clk_clk           (clock_50),
        .reset_reset_n     (key[0]),
        .leds_export       (led_bus),
        .sub_a_gpio_export (gpio_a),
        .sub_b_gpio_export (gpio_b)
    );

    assign ledr[7:0]   = led_bus;
    assign ledr[8]     = sw[0] & ~key[1];
    assign ledr[9]     = sw[1];
    assign gpio0[7:0]  = gpio_a;
    assign gpio0[15:8] = gpio_b;

endmodule
