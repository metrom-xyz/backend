CREATE TABLE vault_versions (
    chain_id INTEGER NOT NULL,
    vault_id BYTEA NOT NULL,
    pool_id BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    position_id BYTEA NOT NULL,
    PRIMARY KEY (
        chain_id,
        vault_id,
        pool_id,
        block_number
    ),
    CONSTRAINT fk_vault FOREIGN KEY (chain_id, vault_id, pool_id) REFERENCES vaults(chain_id, id, pool_id)
);