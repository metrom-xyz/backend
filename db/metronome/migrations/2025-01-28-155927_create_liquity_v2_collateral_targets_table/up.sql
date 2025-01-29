CREATE TABLE liquity_v2_collateral_targets (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    brand VARCHAR(64) NOT NULL,
    collaterals BYTEA[] NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0)
);