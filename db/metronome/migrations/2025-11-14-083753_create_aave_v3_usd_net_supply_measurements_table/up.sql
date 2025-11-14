CREATE TABLE aave_v3_usd_net_supply_measurements (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    measured_at TIMESTAMP(0) NOT NULL,
    brand VARCHAR(64) NOT NULL,
    market BYTEA NOT NULL,
    collateral BYTEA NOT NULL,
    blacklisted_cross_borrow_collaterals BYTEA[] NOT NULL,
    usd_net_supply DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (
        chain_type,
        chain_id,
        brand,
        market,
        collateral,
        blacklisted_cross_borrow_collaterals,
        measured_at
    )
);