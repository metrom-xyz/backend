-- Drop fixed address-length CHECK constraints so non-EVM addresses (Solana/
-- Aptos 32-byte, and Sui tagged coin types up to 96 bytes) can be stored.

ALTER TABLE IF EXISTS campaigns DROP CONSTRAINT IF EXISTS id_length;
ALTER TABLE IF EXISTS campaigns DROP CONSTRAINT IF EXISTS pool_address_length;

ALTER TABLE IF EXISTS positions DROP CONSTRAINT IF EXISTS owner_length;
ALTER TABLE IF EXISTS rewards DROP CONSTRAINT IF EXISTS token_address_length;

ALTER TABLE IF EXISTS claims DROP CONSTRAINT IF EXISTS account_length;
ALTER TABLE IF EXISTS claims DROP CONSTRAINT IF EXISTS token_address_length;

ALTER TABLE IF EXISTS reward_assignments DROP CONSTRAINT IF EXISTS account_length;
ALTER TABLE IF EXISTS reward_assignments DROP CONSTRAINT IF EXISTS token_address_length;

ALTER TABLE IF EXISTS point_assignments DROP CONSTRAINT IF EXISTS account_length;

ALTER TABLE IF EXISTS tvl_measurements DROP CONSTRAINT IF EXISTS pool_address_length;
ALTER TABLE IF EXISTS tvl_measurements DROP CONSTRAINT IF EXISTS pool_id_length;

ALTER TABLE IF EXISTS amm_pools DROP CONSTRAINT IF EXISTS address_length;
ALTER TABLE IF EXISTS amm_pools DROP CONSTRAINT IF EXISTS id_length;
ALTER TABLE IF EXISTS amm_pools DROP CONSTRAINT IF EXISTS pool_id_length;

ALTER TABLE IF EXISTS liquity_v2_debt_positions DROP CONSTRAINT IF EXISTS owner_length;

ALTER TABLE IF EXISTS liquity_v2_collateral_positions DROP CONSTRAINT IF EXISTS owner_length;
ALTER TABLE IF EXISTS liquity_v2_collateral_positions DROP CONSTRAINT IF EXISTS token_address_length;

ALTER TABLE IF EXISTS full_range_amm_pool_liquidity_positions DROP CONSTRAINT IF EXISTS owner_length;
ALTER TABLE IF EXISTS concentrated_amm_pool_liquidity_positions DROP CONSTRAINT IF EXISTS owner_length;

ALTER TABLE IF EXISTS alm_strategy_positions DROP CONSTRAINT IF EXISTS owner_length;
ALTER TABLE IF EXISTS base_weighted_positions DROP CONSTRAINT IF EXISTS owner_length;
