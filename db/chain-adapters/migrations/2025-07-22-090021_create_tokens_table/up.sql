CREATE TABLE tokens (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    address BYTEA NOT NULL,
    name VARCHAR(64) NOT NULL,
    symbol VARCHAR(64) NOT NULL,
    decimals INTEGER NOT NULL,
    PRIMARY KEY (chain_type, chain_id, address)
);