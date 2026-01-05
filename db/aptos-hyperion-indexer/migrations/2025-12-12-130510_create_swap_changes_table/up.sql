CREATE TABLE swap_changes (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    pool_id BYTEA NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    tick INTEGER NOT NULL,
    sqrt_price_x64 NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id)
);