CREATE TABLE token_price_measurements (
    token_address BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    block_timestamp TIMESTAMP(0) NOT NULL,
    price NUMERIC NOT NULL,

    PRIMARY KEY (token_address, block_number, block_timestamp),

    CONSTRAINT fk_token FOREIGN KEY (token_address)
        REFERENCES tokens(address),
    CONSTRAINT token_address_length CHECK(LENGTH(token_address) = 20),
    CONSTRAINT positive_block_number CHECK (block_number > 0),
    CONSTRAINT positive_price CHECK(price >= 0)
);

GRANT SELECT, INSERT, UPDATE, DELETE ON token_price_measurements TO kpi_tracker;

GRANT SELECT ON token_price_measurements TO api;
