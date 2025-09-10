CREATE TABLE stability_pool_targets (
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    collateral_address BYTEA NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
);