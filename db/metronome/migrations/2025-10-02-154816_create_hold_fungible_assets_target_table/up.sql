CREATE TABLE hold_fungible_asset_targets (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    asset_address BYTEA NOT NULL,
    staking_asset_addresses BYTEA [] NOT NULL,
    PRIMARY KEY (chain_type, chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id)
);