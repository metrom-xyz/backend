CREATE TABLE indexing_tasks(
    chain_id INTEGER NOT NULL,
    pool BYTEA NOT NULL,
    campaign_id BYTEA NOT NULL,
    from_time TIMESTAMP NOT NULL,
    to_time TIMESTAMP NOT NULL,
    PRIMARY KEY (chain_id, pool, campaign_id)
);
