CREATE TABLE pool_versions (
    chain_id INTEGER NOT NULL,
    pool_address BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    token_0_tvl NUMERIC NOT NULL,
    token_1_tvl NUMERIC NOT NULL,
    tick INTEGER NOT NULL,
    sqrt_price_x96 NUMERIC NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_address, block_number),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, "address")
);