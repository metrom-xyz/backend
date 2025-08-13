CREATE TABLE transactions(
    chain_id INTEGER NOT NULL,
    "version" BIGINT NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    "from" BYTEA NOT NULL,
    PRIMARY KEY (chain_id, "version")
);