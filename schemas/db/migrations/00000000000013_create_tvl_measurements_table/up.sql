CREATE TABLE tvl_measurements (
    pool_address BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    block_timestamp TIMESTAMP(0) NOT NULL,
    tvl NUMERIC NOT NULL,

    PRIMARY KEY (pool_address, block_number, block_timestamp),

    CONSTRAINT fk_pool FOREIGN KEY (pool_address)
        REFERENCES pools(address),
    CONSTRAINT pool_address_length CHECK (LENGTH(pool_address   ) = 20),
    CONSTRAINT positive_block_number CHECK (block_number > 0),
    CONSTRAINT positive_tvl CHECK (tvl > 0)
);
