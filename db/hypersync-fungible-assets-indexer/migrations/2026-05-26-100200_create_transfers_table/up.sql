CREATE TABLE transfers (
    chain_id     INTEGER   NOT NULL,
    token        BYTEA     NOT NULL,
    block_number BIGINT    NOT NULL,
    log_index    INTEGER   NOT NULL,
    block_time   TIMESTAMP NOT NULL,
    from_address BYTEA     NOT NULL,
    to_address   BYTEA     NOT NULL,
    value        NUMERIC   NOT NULL,
    PRIMARY KEY (chain_id, token, block_number, log_index),
    CONSTRAINT fk_checkpoint FOREIGN KEY (chain_id, token)
        REFERENCES indexing_checkpoints (chain_id, token)
);

CREATE INDEX transfers_by_from
    ON transfers (chain_id, token, from_address, block_number);

CREATE INDEX transfers_by_to
    ON transfers (chain_id, token, to_address, block_number);

CREATE INDEX transfers_by_block
    ON transfers (chain_id, token, block_number);
