CREATE TABLE aave_v3_targets (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    brand VARCHAR(64) NOT NULL,
    market_address BYTEA NOT NULL,
    collateral_address BYTEA NOT NULL,
    PRIMARY KEY (chain_type, chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id)
);