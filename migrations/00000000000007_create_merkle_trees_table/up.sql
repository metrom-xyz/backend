CREATE TABLE merkle_trees (
    chain_id NUMERIC NOT NULL,
    campaign_id BYTEA NOT NULL,
    data BYTEA NOT NULL,

    PRIMARY KEY (chain_id, campaign_id),

    CONSTRAINT fk_campaign
        FOREIGN KEY (chain_id, campaign_id)
            REFERENCES campaigns(chain_id, id)
                ON DELETE CASCADE
);