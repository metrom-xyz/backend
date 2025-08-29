CREATE TABLE liquidity_changes (
    chain_id INTEGER NOT NULL,
    token BYTEA NOT NULL,
    id BYTEA NOT NULL,
    block_number BIGINT NOT NULL,
    debt BOOLEAN NOT NULL,
    account BYTEA NOT NULL,
    delta NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_reserve FOREIGN KEY (chain_id, token) REFERENCES reserves(chain_id, token)
);