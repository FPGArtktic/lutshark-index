// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis
//
// Fixture for the Verilog frontend: a counter instance whose output port
// drives a net, an inout pass-through, a procedural register and an
// instance of a vendor module that is not part of the design.

`include "widths.vh"

module counter #(parameter WIDTH = `CNT_W) (
    input  wire             clk,
    input  wire             en,
    output reg [WIDTH-1:0]  q
);
    always @(posedge clk)
        if (en) q <= q + 1'b1;
endmodule

module top (
    input  wire       clk,
    input  wire [1:0] key,
    inout  wire       sda,
    output wire [7:0] led
);
    wire [7:0] count;
    reg        state;

    counter #(.WIDTH(8)) u_cnt (.clk(clk), .en(key[1]), .q(count));

    pad u_pad (.io(sda));

    altsyncram u_ram (.clock0(clk), .q_a());

    always @(posedge clk)
        state <= ~state | key[0];

    assign led = count;
endmodule

module pad (inout wire io);
    assign io = 1'bz;
endmodule
