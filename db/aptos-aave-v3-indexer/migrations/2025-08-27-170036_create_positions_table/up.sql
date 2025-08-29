CREATE TABLE positions (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    reserve_pool BYTEA NOT NULL,
    reserve_token BYTEA NOT NULL,
    debt BOOLEAN NOT NULL,
    account BYTEA NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_reserve FOREIGN KEY (chain_id, reserve_pool, reserve_token) REFERENCES reserves(chain_id, "pool", token)
);