CREATE TABLE checkpoints(
    chain_id INTEGER NOT NULL PRIMARY KEY,
    last_success_block_number BIGINT NOT NULL,
    last_updated TIMESTAMP,
    last_success_timestamp TIMESTAMP
);