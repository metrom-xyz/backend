CREATE TABLE blocks (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    number BIGINT NOT NULL,
    timestamp TIMESTAMP(0) NOT NULL,
    PRIMARY KEY (chain_type, chain_id, number)
);

CREATE INDEX blocks_at_or_before_idx ON blocks (chain_type, chain_id, timestamp DESC);
