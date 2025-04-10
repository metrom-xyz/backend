ALTER TABLE concentrated_amm_pool_liquidity_positions DROP CONSTRAINT valid_ticks;
ALTER TABLE concentrated_amm_pool_liquidity_positions
ADD CONSTRAINT valid_ticks CHECK (lower_tick <= upper_tick);