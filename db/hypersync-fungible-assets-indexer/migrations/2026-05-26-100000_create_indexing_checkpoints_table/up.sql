CREATE TABLE indexing_checkpoints (
    chain_id           INTEGER   NOT NULL,
    token              BYTEA     NOT NULL,
    last_indexed_block BIGINT    NOT NULL,
    registered_at      TIMESTAMP NOT NULL DEFAULT NOW(),
    status             TEXT      NOT NULL DEFAULT 'backfilling',
    PRIMARY KEY (chain_id, token)
);
