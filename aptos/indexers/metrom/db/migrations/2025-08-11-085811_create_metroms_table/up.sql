CREATE TABLE metroms(
    chain_id INTEGER NOT NULL,
    "address" BYTEA NOT NULL,
    creation_block_number BIGINT NOT NULL,
    PRIMARY KEY (chain_id, "address")
);