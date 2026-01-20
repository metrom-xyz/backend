DROP INDEX IF EXISTS pool_versions_stale_data_idx;
CREATE INDEX pool_versions_stale_data_idx ON pool_versions (chain_id, pool_address, "timestamp");
---
DROP INDEX IF EXISTS tick_versions_stale_data_idx;
CREATE INDEX tick_versions_stale_data_idx ON tick_versions (chain_id, pool_address, tick_id, "timestamp");
---
DROP INDEX IF EXISTS position_versions_stale_data_idx;
CREATE INDEX position_versions_stale_data_idx ON position_versions (chain_id, pool_address, position_id, "timestamp");