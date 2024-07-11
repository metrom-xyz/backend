CREATE TABLE tvl_measurements ( 
    id SERIAL PRIMARY KEY,
    chain_id NUMERIC NOT NULL,
    pool_address BYTEA NOT NULL,
    created_at TIMESTAMP(0) NOT NULL,
    tvl NUMERIC NOT NULL,

    CONSTRAINT positive_tvl CHECK(tvl >= 0)
);
    
CREATE INDEX idx_tvl_measurements_timeseries ON tvl_measurements(
    chain_id,
    pool_address,
    created_at
);