CREATE TABLE indexing_tasks (
    chain_id    INTEGER   NOT NULL,
    token       BYTEA     NOT NULL,
    campaign_id BYTEA     NOT NULL,
    from_time   TIMESTAMP NOT NULL,
    to_time     TIMESTAMP NOT NULL,
    PRIMARY KEY (chain_id, token, campaign_id),
    CONSTRAINT fk_checkpoint FOREIGN KEY (chain_id, token)
        REFERENCES indexing_checkpoints (chain_id, token)
);

CREATE INDEX indexing_tasks_by_token
    ON indexing_tasks (chain_id, token);
