CREATE TABLE balance_snapshots (
    chain_id       INTEGER NOT NULL,
    token          BYTEA   NOT NULL,
    account        BYTEA   NOT NULL,
    snapshot_block BIGINT  NOT NULL,
    balance        NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, token, account),
    CONSTRAINT fk_checkpoint FOREIGN KEY (chain_id, token)
        REFERENCES indexing_checkpoints (chain_id, token)
);

CREATE INDEX balance_snapshots_by_token
    ON balance_snapshots (chain_id, token);
