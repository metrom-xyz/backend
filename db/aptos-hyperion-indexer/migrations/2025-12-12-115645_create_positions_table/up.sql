CREATE TABLE positions (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    id BYTEA NOT NULL,
    lower_tick INTEGER NOT NULL,
    upper_tick INTEGER NOT NULL,
    "owner" BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    deleted BOOLEAN NOT NULL,
    PRIMARY KEY (chain_id, pool_id, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_id) REFERENCES pools(chain_id, id)
);