CREATE TABLE transactions (
    hash BYTEA NOT NULL PRIMARY KEY,
    nonce INTEGER NOT NULL,
    body JSONB NOT NULL,
    broadcasted_at TIMESTAMP(0) NOT NULL,

    CONSTRAINT hash_length CHECK (LENGTH(hash) = 32),
    CONSTRAINT positive_nonce CHECK (nonce >= 0)
);