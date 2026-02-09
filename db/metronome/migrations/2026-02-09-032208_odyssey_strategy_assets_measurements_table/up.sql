CREATE TABLE odyssey_strategy_asset_measurements (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    measured_at TIMESTAMP(0) NOT NULL,
    brand VARCHAR(64) NOT NULL,
    strategy_id INT NOT NULL,
    asset BYTEA NOT NULL,
    usd_total_deposited DOUBLE PRECISION NOT NULL,
    usd_total_allocated DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (
        chain_type,
        chain_id,
        brand,
        strategy_id,
        asset,
        measured_at
    )
);