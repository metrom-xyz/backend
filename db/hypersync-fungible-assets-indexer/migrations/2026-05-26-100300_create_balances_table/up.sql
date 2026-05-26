CREATE TABLE balances (
    chain_id           INTEGER NOT NULL,
    token              BYTEA   NOT NULL,
    account            BYTEA   NOT NULL,
    balance            NUMERIC NOT NULL,
    last_updated_block BIGINT  NOT NULL,
    PRIMARY KEY (chain_id, token, account),
    CONSTRAINT fk_checkpoint FOREIGN KEY (chain_id, token)
        REFERENCES indexing_checkpoints (chain_id, token)
);

CREATE INDEX balances_by_token
    ON balances (chain_id, token);
