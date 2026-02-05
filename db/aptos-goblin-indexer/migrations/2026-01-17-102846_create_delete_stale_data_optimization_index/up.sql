CREATE INDEX vault_versions_stale_data_idx ON vault_versions (
    chain_id,
    vault_id,
    pool_id,
    "timestamp"
);
CREATE INDEX position_versions_stale_data_idx ON position_versions (
    chain_id,
    vault_id,
    pool_id,
    "owner",
    "timestamp"
);