CREATE TABLE indexing_checkpoints (
    chain_id           INTEGER   NOT NULL,
    token              BYTEA     NOT NULL,
    last_indexed_block BIGINT    NOT NULL DEFAULT 0,
    registered_at      TIMESTAMP NOT NULL DEFAULT NOW(),
    active             BOOLEAN   NOT NULL DEFAULT TRUE,
    PRIMARY KEY (chain_id, token)
);
