CREATE TABLE transactions (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    hash BYTEA NOT NULL,
    nonce INTEGER NOT NULL,
    body JSONB NOT NULL,
    broadcasted_at TIMESTAMP(0) NOT NULL,
    PRIMARY KEY (chain_type, chain_id, hash)
);