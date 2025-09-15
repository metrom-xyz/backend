CREATE TABLE events (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    oft BYTEA NOT NULL,
    asset BYTEA NOT NULL,
    account BYTEA NOT NULL,
    delta NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id)
);