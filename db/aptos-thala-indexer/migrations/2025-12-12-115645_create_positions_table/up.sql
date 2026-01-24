CREATE TABLE positions (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    id BYTEA NOT NULL,
    lower_tick BIGINT NOT NULL,
    upper_tick BIGINT NOT NULL,
    "owner" BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_id, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id)
);