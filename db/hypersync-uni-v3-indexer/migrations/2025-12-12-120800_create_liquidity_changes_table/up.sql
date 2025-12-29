CREATE TABLE liquidity_changes (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    pool_id BYTEA NOT NULL,
    position_id BYTEA NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    delta NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id),
    CONSTRAINT fk_position FOREIGN KEY (chain_id, pool_id, position_id) REFERENCES positions(chain_id, pool_id, id)
);