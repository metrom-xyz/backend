ALTER TABLE amm_pools
    RENAME COLUMN address TO id;
ALTER TABLE tvl_measurements
    RENAME COLUMN pool_address TO pool_id;