CREATE TABLE indexing_checkpoints(
    chain_id INTEGER NOT NULL,
    pool BYTEA NOT NULL,
    last_success_slot BIGINT NOT NULL DEFAULT 0,
    last_success_timestamp TIMESTAMP,
    last_updated TIMESTAMP,
    active BOOLEAN NOT NULL DEFAULT TRUE,
    PRIMARY KEY (chain_id, pool)
);
