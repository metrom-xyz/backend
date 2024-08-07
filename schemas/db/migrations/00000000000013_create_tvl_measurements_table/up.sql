CREATE TABLE tvl_measurements (
    pool_address BYTEA PRIMARY KEY,
    measured_at TIMESTAMP(0) NOT NULL,
    tvl NUMERIC NOT NULL,

    CONSTRAINT fk_pool FOREIGN KEY (pool_address)
        REFERENCES pools(address)
);
