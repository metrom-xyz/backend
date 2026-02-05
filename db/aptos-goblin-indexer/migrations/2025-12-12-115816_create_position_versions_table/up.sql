CREATE TABLE position_versions (
    chain_id INTEGER NOT NULL,
    vault_id BYTEA NOT NULL,
    pool_id BYTEA NOT NULL,
    "owner" BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    shares NUMERIC NOT NULL,
    PRIMARY KEY (
        chain_id,
        vault_id,
        pool_id,
        "owner",
        block_number
    ),
    CONSTRAINT fk_vault FOREIGN KEY (chain_id, vault_id, pool_id) REFERENCES vaults(chain_id, id, pool_id),
    CONSTRAINT fk_position FOREIGN KEY (chain_id, vault_id, pool_id, "owner") REFERENCES positions(chain_id, vault_id, pool_id, "owner")
);