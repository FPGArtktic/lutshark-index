// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Mateusz Okulanis
//
// Top level of the "hps_soc" fixture (Terasic DE10-Nano, Cyclone V SoC).
// Instantiates the Platform Designer system soc_system and wires the HPS
// DDR3 and HPS I/O conduits to dedicated HPS pins, the PIOs to FPGA pins.

module de10nano_top (
    // FPGA clock, keys, switches, LEDs
    input  wire        FPGA_CLK1_50,
    input  wire [1:0]  KEY,
    input  wire [3:0]  SW,
    output wire [7:0]  LED,

    // HPS DDR3 SDRAM
    output wire [14:0] HPS_DDR3_ADDR,
    output wire [2:0]  HPS_DDR3_BA,
    output wire        HPS_DDR3_CK_P,
    output wire        HPS_DDR3_CK_N,
    output wire        HPS_DDR3_CKE,
    output wire        HPS_DDR3_CS_N,
    output wire        HPS_DDR3_RAS_N,
    output wire        HPS_DDR3_CAS_N,
    output wire        HPS_DDR3_WE_N,
    output wire        HPS_DDR3_RESET_N,
    inout  wire [31:0] HPS_DDR3_DQ,
    inout  wire [3:0]  HPS_DDR3_DQS_P,
    inout  wire [3:0]  HPS_DDR3_DQS_N,
    output wire        HPS_DDR3_ODT,
    output wire [3:0]  HPS_DDR3_DM,
    input  wire        HPS_DDR3_RZQ,

    // HPS UART0 and SD card
    input  wire        HPS_UART_RX,
    output wire        HPS_UART_TX,
    output wire        HPS_SD_CLK,
    inout  wire        HPS_SD_CMD,
    inout  wire [3:0]  HPS_SD_DATA
);

    wire [7:0] led_bus;

    soc_system u_soc_system (
        .clk_clk                     (FPGA_CLK1_50),
        .reset_reset_n               (KEY[0]),

        // Exported HPS DDR3 conduit (hps_0.memory)
        .memory_mem_a                (HPS_DDR3_ADDR),
        .memory_mem_ba               (HPS_DDR3_BA),
        .memory_mem_ck               (HPS_DDR3_CK_P),
        .memory_mem_ck_n             (HPS_DDR3_CK_N),
        .memory_mem_cke              (HPS_DDR3_CKE),
        .memory_mem_cs_n             (HPS_DDR3_CS_N),
        .memory_mem_ras_n            (HPS_DDR3_RAS_N),
        .memory_mem_cas_n            (HPS_DDR3_CAS_N),
        .memory_mem_we_n             (HPS_DDR3_WE_N),
        .memory_mem_reset_n          (HPS_DDR3_RESET_N),
        .memory_mem_dq               (HPS_DDR3_DQ),
        .memory_mem_dqs              (HPS_DDR3_DQS_P),
        .memory_mem_dqs_n            (HPS_DDR3_DQS_N),
        .memory_mem_odt              (HPS_DDR3_ODT),
        .memory_mem_dm               (HPS_DDR3_DM),
        .memory_oct_rzqin            (HPS_DDR3_RZQ),

        // Exported HPS I/O conduit (hps_0.hps_io)
        .hps_io_hps_io_uart0_inst_RX (HPS_UART_RX),
        .hps_io_hps_io_uart0_inst_TX (HPS_UART_TX),
        .hps_io_hps_io_sdio_inst_CLK (HPS_SD_CLK),
        .hps_io_hps_io_sdio_inst_CMD (HPS_SD_CMD),
        .hps_io_hps_io_sdio_inst_D0  (HPS_SD_DATA[0]),
        .hps_io_hps_io_sdio_inst_D1  (HPS_SD_DATA[1]),
        .hps_io_hps_io_sdio_inst_D2  (HPS_SD_DATA[2]),
        .hps_io_hps_io_sdio_inst_D3  (HPS_SD_DATA[3]),

        // FPGA-side PIOs behind the lightweight HPS-to-FPGA bridge
        .led_pio_export              (led_bus),
        .fpga_sub_sw_export          (SW)
    );

    assign LED[6:0] = led_bus[6:0];
    assign LED[7]   = led_bus[7] | ~KEY[1];

endmodule
