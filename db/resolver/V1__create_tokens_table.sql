CREATE TABLE tokens (
    chain_id INTEGER NOT NULL,
    address BYTEA NOT NULL,
    name VARCHAR(64) NOT NULL,
    symbol VARCHAR(32) NOT NULL,
    decimals INTEGER NOT NULL,
    PRIMARY KEY (chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20)
);