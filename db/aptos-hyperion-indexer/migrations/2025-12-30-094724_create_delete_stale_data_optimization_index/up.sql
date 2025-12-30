CREATE INDEX pool_versions_stale_data_idx ON pool_versions (chain_id, pool_id, "timestamp" DESC);
CREATE INDEX liquidity_changes_stale_data_idx ON liquidity_changes (chain_id, "timestamp" DESC);
CREATE INDEX swap_changes_stale_data_idx ON swap_changes (chain_id, "timestamp" DESC);
CREATE INDEX liquidity_transfers_stale_data_idx ON liquidity_transfers (chain_id, "timestamp" DESC);