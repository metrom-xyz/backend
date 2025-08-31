CREATE TABLE aave_v3_measurements (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    measured_at TIMESTAMP(0) NOT NULL,
    brand VARCHAR(64) NOT NULL,
    market BYTEA NOT NULL,
    collateral BYTEA NOT NULL,
    supply DOUBLE PRECISION NOT NULL,
    debt DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (
        chain_type,
        chain_id,
        brand,
        market,
        collateral,
        measured_at
    )
);