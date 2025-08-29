CREATE TABLE checkpoints(
    chain_id INTEGER NOT NULL PRIMARY KEY,
    last_success_version BIGINT NOT NULL,
    last_updated TIMESTAMP,
    last_transaction_timestamp TIMESTAMP
);