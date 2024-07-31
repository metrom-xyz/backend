CREATE TABLE tvl_measurements (
    id SERIAL PRIMARY KEY,
    pool_address BYTEA NOT NULL,
    measured_at TIMESTAMP(0) NOT NULL,
    tvl NUMERIC NOT NULL,

    CONSTRAINT fk_pool FOREIGN KEY (pool_address)
        REFERENCES pools(address)
);
