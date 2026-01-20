CREATE INDEX pool_versions_stale_data_idx ON pool_versions (chain_id, pool_address, "timestamp" DESC);
CREATE INDEX tick_versions_stale_data_idx ON tick_versions (
    chain_id,
    pool_address,
    tick_id,
    "timestamp" DESC
);
CREATE INDEX position_versions_stale_data_idx ON position_versions (
    chain_id,
    pool_address,
    position_id,
    "timestamp" DESC
);