CREATE TABLE reserve_versions (
    chain_id INTEGER NOT NULL,
    reserve_pool BYTEA NOT NULL,
    reserve_token BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    liquidity_index NUMERIC NOT NULL,
    borrow_index NUMERIC NOT NULL,
    supply NUMERIC NOT NULL,
    debt NUMERIC NOT NULL,
    PRIMARY KEY (
        chain_id,
        reserve_pool,
        reserve_token,
        block_number
    ),
    CONSTRAINT fk_reserve FOREIGN KEY (chain_id, reserve_pool, reserve_token) REFERENCES reserves(chain_id, "pool", token)
);