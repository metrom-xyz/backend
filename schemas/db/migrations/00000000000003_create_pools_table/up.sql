CREATE TABLE pools (
    address BYTEA PRIMARY KEY,
    amm CHARACTER VARYING(32) NOT NULL,
    fee NUMERIC NOT NULL,
    token0_address BYTEA NOT NULL,
    token1_address BYTEA NOT NULL,

    CONSTRAINT fk_token0 FOREIGN KEY (token0_address)
        REFERENCES tokens(address),
    CONSTRAINT fk_token1 FOREIGN KEY (token1_address)
        REFERENCES tokens(address),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20),
    CONSTRAINT positive_fee CHECK (fee >= 0),
    CONSTRAINT token0_address_length CHECK (LENGTH(token0_address) = 20),
    CONSTRAINT token1_address_length CHECK (LENGTH(token1_address) = 20)
);