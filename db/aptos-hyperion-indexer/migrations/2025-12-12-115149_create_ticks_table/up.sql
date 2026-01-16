CREATE TABLE ticks (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    id INTEGER NOT NULL,
    liquidity_gross NUMERIC NOT NULL,
    liquidity_net NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_id, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id)
);