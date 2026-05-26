CREATE TABLE campaign_tokens (
    chain_id    INTEGER NOT NULL,
    token       BYTEA   NOT NULL,
    campaign_id BYTEA   NOT NULL,
    from_block  BIGINT  NOT NULL,
    to_block    BIGINT  NOT NULL,
    PRIMARY KEY (chain_id, token, campaign_id),
    CONSTRAINT fk_checkpoint FOREIGN KEY (chain_id, token)
        REFERENCES indexing_checkpoints (chain_id, token)
);

CREATE INDEX campaign_tokens_by_token
    ON campaign_tokens (chain_id, token);
