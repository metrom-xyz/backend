ALTER TABLE amm_pool_liquidity_targets
ADD COLUMN invert_tokens BOOLEAN DEFAULT false;
ALTER TABLE amm_pool_liquidity_targets
ALTER COLUMN invert_tokens
SET NOT NULL;