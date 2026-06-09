CREATE TABLE position_versions (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    position_id BYTEA NOT NULL,
    slot BIGINT NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    "owner" BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_id, position_id, slot),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id),
    CONSTRAINT fk_position FOREIGN KEY (chain_id, pool_id, position_id) REFERENCES positions(chain_id, pool_id, id)
);
