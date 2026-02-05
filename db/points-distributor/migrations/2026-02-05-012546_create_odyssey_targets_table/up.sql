CREATE TABLE odyssey_targets (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    brand VARCHAR(32) NOT NULL,
    strategy_id INT NOT NULL,
    asset BYTEA NOT NULL,
    PRIMARY KEY (chain_type, chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id)
);