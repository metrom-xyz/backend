CREATE TABLE vaults (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    "pool" BYTEA NOT NULL,
    PRIMARY KEY (chain_id, id)
);