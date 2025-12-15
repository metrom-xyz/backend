CREATE TABLE liquidity_transfers (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    id BYTEA NOT NULL,
    position_id BYTEA NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    "from" BYTEA NOT NULL,
    "to" BYTEA NOT NULL,
    PRIMARY KEY (chain_id, position_id, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id),
    CONSTRAINT fk_position FOREIGN KEY (chain_id, pool_id, position_id) REFERENCES positions(chain_id, pool_id, id)
);