CREATE TABLE liquity_v2_measurements (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    measured_at TIMESTAMP(0) NOT NULL,
    brand VARCHAR(64) NOT NULL,
    address BYTEA NOT NULL,
    minted_debt DOUBLE PRECISION NOT NULL,
    stability_pool_debt DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (
        chain_type,
        chain_id,
        brand,
        address,
        measured_at
    )
);