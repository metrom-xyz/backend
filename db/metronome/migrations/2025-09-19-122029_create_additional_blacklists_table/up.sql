CREATE TABLE additional_blacklists (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    account BYTEA NOT NULL,
    PRIMARY KEY (chain_type, chain_id, campaign_id, account),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id),
);