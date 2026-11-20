// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis
//
// Clock divider: toggles `tick` every 2**DIV_BIT input cycles.

`include "defs.vh"

module blink_div #(
    parameter integer DIV_BIT = 24,
    parameter         INVERT  = 1'b0
) (
    input  wire clk,
    input  wire rst_n,
    input  wire enable,
    output wire tick
);

    reg [`CNT_WIDTH-1:0] count;

    always @(posedge clk or negedge rst_n) begin
        if (!rst_n)
            count <= {`CNT_WIDTH{1'b0}};
        else if (enable)
            count <= count + 1'b1;
    end

    assign tick = count[DIV_BIT] ^ INVERT;

endmodule
