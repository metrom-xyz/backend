CREATE TABLE vaults (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    pool_id BYTEA NOT NULL,
    position_id BYTEA NOT NULL,
    PRIMARY KEY (chain_id, id, pool_id)
);