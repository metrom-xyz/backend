CREATE TABLE token_protocols (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    address BYTEA NOT NULL,
    slug TEXT NOT NULL,
    PRIMARY KEY (chain_type, chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0)
);
