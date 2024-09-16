CREATE TABLE tvl_measurements (
    chain_id NUMERIC NOT NULL,
    pool_address BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    block_timestamp TIMESTAMP(0) NOT NULL,
    tvl DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (
        chain_id,
        pool_address,
        block_number,
        block_timestamp
    ),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT pool_address_length CHECK (LENGTH(pool_address) = 20),
    CONSTRAINT positive_block_number CHECK (block_number >= 0),
    CONSTRAINT positive_tvl CHECK (tvl >= 0)
);