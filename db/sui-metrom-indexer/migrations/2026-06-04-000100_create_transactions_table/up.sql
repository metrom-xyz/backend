CREATE TABLE transactions (
    chain_id INTEGER NOT NULL,
    tx_digest BYTEA NOT NULL,
    checkpoint_sequence_number BIGINT NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    sender BYTEA NOT NULL,
    PRIMARY KEY (chain_id, tx_digest)
);
