CREATE TABLE position_versions (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    position_id BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    "owner" BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    deleted BOOLEAN NOT NULL,
    PRIMARY KEY (chain_id, pool_id, position_id, block_number),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id),
    CONSTRAINT fk_position FOREIGN KEY (chain_id, pool_id, position_id) REFERENCES positions(chain_id, pool_id, id)
);