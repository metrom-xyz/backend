CREATE TABLE multisigs (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    "address" BYTEA NOT NULL,
    PRIMARY KEY (chain_type, chain_id, "address")
);