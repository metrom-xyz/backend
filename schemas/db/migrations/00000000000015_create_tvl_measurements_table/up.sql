CREATE TABLE tvl_measurements (
    id SERIAL PRIMARY KEY,
    chain_id NUMERIC NOT NULL,
    pool_address BYTEA NOT NULL,
    created_at TIMESTAMP(0) NOT NULL,
    tvl NUMERIC NOT NULL
);
