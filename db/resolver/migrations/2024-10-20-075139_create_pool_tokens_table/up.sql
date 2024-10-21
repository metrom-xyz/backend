CREATE TABLE pool_tokens (
    chain_id INTEGER NOT NULL,
    pool_address BYTEA NOT NULL,
    token_address BYTEA NOT NULL,
    PRIMARY KEY (chain_id, pool_address, token_address),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, address),
    CONSTRAINT fk_token FOREIGN KEY (chain_id, token_address) REFERENCES tokens(chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT pool_address_length CHECK (LENGTH(pool_address) = 20),
    CONSTRAINT token_address_length CHECK (LENGTH(token_address) = 20)
);
