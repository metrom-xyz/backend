CREATE TABLE tick_versions (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    tick_id INTEGER NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    liquidity_gross NUMERIC NOT NULL,
    liquidity_net NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_id, tick_id, block_number),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id),
    CONSTRAINT fk_tick FOREIGN KEY (chain_id, pool_id, tick_id) REFERENCES ticks(chain_id, pool_id, id)
);