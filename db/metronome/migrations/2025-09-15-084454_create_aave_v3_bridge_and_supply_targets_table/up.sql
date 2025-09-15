CREATE TABLE aave_v3_bridge_and_supply_targets (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    bridge_brand VARCHAR(64) NOT NULL,
    aave_v3_brand VARCHAR(64) NOT NULL,
    aave_v3_market_address BYTEA NOT NULL,
    aave_v3_collateral_address BYTEA NOT NULL,
    PRIMARY KEY (chain_type, chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id)
);