ALTER TABLE amm_pools
ADD COLUMN liquidity_type VARCHAR(32) NOT NULL DEFAULT 'concentrated';
ALTER TABLE amm_pools
ALTER COLUMN liquidity_type DROP DEFAULT;