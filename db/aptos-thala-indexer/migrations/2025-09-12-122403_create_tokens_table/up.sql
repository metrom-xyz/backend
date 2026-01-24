CREATE TABLE tokens(
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    symbol VARCHAR(32) NOT NULL,
    "name" VARCHAR(32) NOT NULL,
    decimals INTEGER NOT NULL,
    PRIMARY KEY (chain_id, id)
);