CREATE TABLE merkle_trees (
    campaign_id BYTEA NOT NULL,
    data BYTEA NOT NULL,

    PRIMARY KEY (campaign_id),

    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id)
        REFERENCES campaigns(id) ON DELETE CASCADE
);