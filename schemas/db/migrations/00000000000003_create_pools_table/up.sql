CREATE TABLE pools (
    chain_id NUMERIC NOT NULL,
    address BYTEA NOT NULL,
    amm CHARACTER VARYING(32) NOT NULL,
    fee NUMERIC NOT NULL,
    token0_address BYTEA NOT NULL,
    token1_address BYTEA NOT NULL,
    PRIMARY KEY (chain_id, address),
    CONSTRAINT fk_token0 FOREIGN KEY (chain_id, token0_address) REFERENCES tokens(chain_id, address),
    CONSTRAINT fk_token1 FOREIGN KEY (chain_id, token1_address) REFERENCES tokens(chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20),
    CONSTRAINT positive_fee CHECK (fee >= 0),
    CONSTRAINT token0_address_length CHECK (LENGTH(token0_address) = 20),
    CONSTRAINT token1_address_length CHECK (LENGTH(token1_address) = 20)
);