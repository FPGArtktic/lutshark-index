// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis
//
// Top level of the "simple" fixture: two parameterised dividers drive
// the LEDs, a generate loop builds a walking pattern on the rest.

`include "defs.vh"

module blinky_top (
    input  wire       clk,
    input  wire       rst_n,
    input  wire [1:0] key,
    output wire [9:0] led
);

    wire slow_tick;
    wire fast_tick;
    wire [7:0] pattern;

    // Two instances of the same module with different parameters.
    blink_div #(
        .DIV_BIT(24),
        .INVERT (1'b0)
    ) u_div_slow (
        .clk   (clk),
        .rst_n (rst_n),
        .enable(key[0]),
        .tick  (slow_tick)
    );

    blink_div #(
        .DIV_BIT(`CNT_WIDTH - 4),
        .INVERT (1'b1)
    ) u_div_fast (
        .clk   (clk),
        .rst_n (rst_n),
        .enable(key[1]),
        .tick  (fast_tick)
    );

    // Generate block: each pattern bit mixes both ticks with its index.
    genvar i;
    generate
        for (i = 0; i < 8; i = i + 1) begin : g_pattern
            assign pattern[i] = (i % 2 == 0) ? slow_tick : fast_tick;
        end
    endgenerate

    assign led[0]   = slow_tick;
    assign led[1]   = fast_tick;
    assign led[9:2] = pattern;

endmodule
