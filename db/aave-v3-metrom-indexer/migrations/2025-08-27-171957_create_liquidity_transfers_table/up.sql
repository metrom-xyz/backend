CREATE TABLE liquidity_transfers (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    token BYTEA NOT NULL,
    "from" BYTEA NOT NULL,
    "to" BYTEA NOT NULL,
    amount NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_reserve FOREIGN KEY (chain_id, token) REFERENCES reserves(chain_id, token)
);