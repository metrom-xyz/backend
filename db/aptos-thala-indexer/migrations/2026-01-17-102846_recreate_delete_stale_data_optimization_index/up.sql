CREATE INDEX pool_versions_stale_data_idx ON pool_versions (chain_id, pool_id, "timestamp");
CREATE INDEX tick_versions_stale_data_idx ON tick_versions (chain_id, pool_id, tick_id, "timestamp");
CREATE INDEX position_versions_stale_data_idx ON position_versions (chain_id, pool_id, position_id, "timestamp");