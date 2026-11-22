-- SPDX-License-Identifier: AGPL-3.0-only
-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis
--
-- Fixture for the VHDL frontend: entity and component instances, a state
-- machine, an output port driven through a port map and an instance of a
-- vendor component that cannot be resolved.

library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;

entity top is
  port (
    clk : in  std_logic;
    key : in  std_logic_vector(1 downto 0);
    led : out std_logic_vector(7 downto 0)
  );
end entity top;

architecture rtl of top is
  component counter is
    generic (WIDTH : positive := 8);
    port (
      clk : in  std_logic;
      rst : in  std_logic;
      en  : in  std_logic;
      q   : out unsigned(WIDTH - 1 downto 0)
    );
  end component counter;

  component altsyncram is
    port (clock0 : in std_logic);
  end component altsyncram;

  type state_t is (IDLE, RUN);
  signal state : state_t;
  signal count : unsigned(7 downto 0);
  signal spare : unsigned(7 downto 0);
begin
  u_cnt : entity work.counter
    port map (clk => clk, rst => key(0), en => key(1), q => count);

  u_spare : counter
    port map (clk => clk, rst => '0', en => '1', q => spare);

  u_ram : altsyncram
    port map (clock0 => clk);

  fsm : process (clk)
  begin
    if rising_edge(clk) then
      case state is
        when IDLE => if key(1) = '1' then state <= RUN; end if;
        when RUN  => state <= IDLE;
      end case;
    end if;
  end process fsm;

  led <= std_logic_vector(count);
end architecture rtl;
