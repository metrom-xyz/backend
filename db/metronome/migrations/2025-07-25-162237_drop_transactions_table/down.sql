CREATE TABLE transactions (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    hash BYTEA NOT NULL,
    nonce INTEGER NOT NULL,
    body JSONB NOT NULL,
    broadcasted_at TIMESTAMP(0) NOT NULL,
    PRIMARY KEY (chain_id, hash),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT hash_length CHECK (LENGTH(hash) = 32),
    CONSTRAINT positive_nonce CHECK (nonce >= 0)
);