CREATE TABLE concentrated_amm_pools (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    address BYTEA NOT NULL,
    factory BYTEA NOT NULL,
    token_0 BYTEA NOT NULL,
    token_1 BYTEA NOT NULL,
    PRIMARY KEY (chain_type, chain_id, address)
);
