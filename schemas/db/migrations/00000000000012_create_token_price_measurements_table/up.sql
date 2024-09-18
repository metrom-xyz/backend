CREATE TABLE token_price_measurements (
    chain_id NUMERIC NOT NULL,
    token_address BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    block_timestamp TIMESTAMP(0) NOT NULL,
    price DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (
        chain_id,
        token_address,
        block_number,
        block_timestamp
    ),
    CONSTRAINT fk_token FOREIGN KEY (chain_id, token_address) REFERENCES tokens(chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT token_address_length CHECK(LENGTH(token_address) = 20),
    CONSTRAINT positive_block_number CHECK (block_number >= 0),
    CONSTRAINT positive_price CHECK(price >= 0)
);