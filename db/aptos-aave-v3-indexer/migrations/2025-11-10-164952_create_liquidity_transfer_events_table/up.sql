CREATE TABLE liquidity_transfers (
    chain_id INTEGER NOT NULL,
    reserve_pool BYTEA NOT NULL,
    reserve_token BYTEA NOT NULL,
    id BYTEA NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    debt BOOLEAN NOT NULL,
    "from" BYTEA NOT NULL,
    "to" BYTEA NOT NULL,
    amount NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_reserve FOREIGN KEY (chain_id, reserve_pool, reserve_token) REFERENCES reserves(chain_id, "pool", token)
);