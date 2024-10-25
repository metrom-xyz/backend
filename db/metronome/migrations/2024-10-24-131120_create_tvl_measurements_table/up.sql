CREATE TABLE tvl_measurements (
    chain_id INTEGER NOT NULL,
    pool_address BYTEA NOT NULL,
    measured_at TIMESTAMP(0) NOT NULL,
    value DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (chain_id, pool_address, measured_at),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT pool_address_length CHECK (LENGTH(pool_address) = 20),
    CONSTRAINT positive_value CHECK (value >= 0)
)