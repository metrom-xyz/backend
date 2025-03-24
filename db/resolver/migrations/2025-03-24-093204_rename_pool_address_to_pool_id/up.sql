ALTER TABLE amm_pools
    RENAME COLUMN address TO id;
ALTER TABLE amm_pool_tokens
    RENAME COLUMN pool_address TO pool_id;