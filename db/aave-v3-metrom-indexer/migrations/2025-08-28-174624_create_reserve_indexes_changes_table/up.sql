CREATE TABLE reserve_indexes_changes (
    chain_id INTEGER NOT NULL,
    token BYTEA NOT NULL,
    id BYTEA NOT NULL,
    liquidity_index NUMERIC NOT NULL,
    borrow_index NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_reserve FOREIGN KEY (chain_id, token) REFERENCES reserves(chain_id, token)
);