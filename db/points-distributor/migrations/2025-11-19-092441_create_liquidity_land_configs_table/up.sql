CREATE TABLE liquidity_land_configs(
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    brand VARCHAR(32) NOT NULL,
    "endpoint" VARCHAR(64) NOT NULL,
    multiplier DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (chain_type, chain_id, brand)
);