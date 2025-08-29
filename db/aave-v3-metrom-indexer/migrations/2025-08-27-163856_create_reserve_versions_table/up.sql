CREATE TABLE reserve_versions (
    chain_id INTEGER NOT NULL,
    token BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    liquidity_index NUMERIC NOT NULL,
    borrow_index NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, token, block_number),
    CONSTRAINT fk_reserve FOREIGN KEY (chain_id, token) REFERENCES reserves(chain_id, token)
);