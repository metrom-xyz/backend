CREATE TABLE positions (
    chain_id INTEGER NOT NULL,
    pool_address BYTEA NOT NULL,
    id BYTEA NOT NULL,
    lower_tick INTEGER NOT NULL,
    upper_tick INTEGER NOT NULL,
    direct BOOLEAN NOT NULL,
    "owner" BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_address, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, "address")
);