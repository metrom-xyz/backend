ALTER TABLE tvl_measurements
    RENAME COLUMN pool_id TO pool_address;
ALTER TABLE amm_pools
    RENAME COLUMN id TO address;