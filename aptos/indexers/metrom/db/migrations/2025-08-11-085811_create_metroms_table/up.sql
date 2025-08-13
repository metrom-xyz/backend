CREATE TABLE metroms(
    chain_id INTEGER NOT NULL,
    "address" BYTEA NOT NULL,
    creation_block_number BIGINT NOT NULL,
    creation_timestamp TIMESTAMP(0) NOT NULL,
    PRIMARY KEY (chain_id, "address")
);