// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis
//
// Minimal Avalon-MM slave with an LED output conduit.
//   offset 0: LED value (RW)
//   offset 1: blink mask (RW)

module led_ctrl #(
    parameter integer LED_WIDTH = 8
) (
    input  wire                 clk,
    input  wire                 reset,
    input  wire [1:0]           avs_address,
    input  wire                 avs_read,
    input  wire                 avs_write,
    input  wire [31:0]          avs_writedata,
    output reg  [31:0]          avs_readdata,
    output wire [LED_WIDTH-1:0] coe_leds
);

    reg [LED_WIDTH-1:0] led_value;
    reg [LED_WIDTH-1:0] blink_mask;

    always @(posedge clk) begin
        if (reset) begin
            led_value  <= {LED_WIDTH{1'b0}};
            blink_mask <= {LED_WIDTH{1'b0}};
        end else if (avs_write) begin
            case (avs_address)
                2'd0: led_value  <= avs_writedata[LED_WIDTH-1:0];
                2'd1: blink_mask <= avs_writedata[LED_WIDTH-1:0];
                default: ;
            endcase
        end
    end

    always @(posedge clk) begin
        if (avs_read) begin
            case (avs_address)
                2'd0:    avs_readdata <= {{(32-LED_WIDTH){1'b0}}, led_value};
                2'd1:    avs_readdata <= {{(32-LED_WIDTH){1'b0}}, blink_mask};
                default: avs_readdata <= 32'd0;
            endcase
        end
    end

    assign coe_leds = led_value ^ blink_mask;

endmodule
