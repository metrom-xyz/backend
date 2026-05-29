CREATE TABLE amm_pool_lp_tokens (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    address BYTEA NOT NULL,
    dex_id TEXT NOT NULL,
    base_token_symbol TEXT NOT NULL,
    quote_token_symbol TEXT NOT NULL,
    PRIMARY KEY (chain_type, chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0)
);
