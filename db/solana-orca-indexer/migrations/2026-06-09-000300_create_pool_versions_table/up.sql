CREATE TABLE pool_versions (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    slot BIGINT NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    tick INTEGER NOT NULL,
    sqrt_price NUMERIC NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_id, slot),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id)
);
