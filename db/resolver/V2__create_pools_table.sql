CREATE TABLE pools (
    chain_id INTEGER NOT NULL,
    address BYTEA NOT NULL,
    amm VARCHAR(32) NOT NULL,
    token0_address BYTEA NOT NULL,
    token1_address BYTEA NOT NULL,
    fee DOUBLE PRECISION,
    PRIMARY KEY (chain_id, address),
    CONSTRAINT fk_token0 FOREIGN KEY (chain_id, token0_address) REFERENCES tokens(chain_id, address),
    CONSTRAINT fk_token1 FOREIGN KEY (chain_id, token1_address) REFERENCES tokens(chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20),
    CONSTRAINT token0_address_length CHECK (LENGTH(token0_address) = 20),
    CONSTRAINT token1_address_length CHECK (LENGTH(token1_address) = 20)
);