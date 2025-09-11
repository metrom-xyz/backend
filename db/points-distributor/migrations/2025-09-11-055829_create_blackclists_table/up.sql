CREATE TABLE blacklists(
    chain_type VARCHAR(32),
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    items BYTEA[] NOT NULL,
    PRIMARY KEY (chain_type, chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id)
);