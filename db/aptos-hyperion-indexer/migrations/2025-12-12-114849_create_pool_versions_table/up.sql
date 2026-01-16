CREATE TABLE pool_versions (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    token_a_tvl NUMERIC NOT NULL,
    token_b_tvl NUMERIC NOT NULL,
    tick INTEGER NOT NULL,
    sqrt_price_x64 NUMERIC NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_id, block_number),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id)
);