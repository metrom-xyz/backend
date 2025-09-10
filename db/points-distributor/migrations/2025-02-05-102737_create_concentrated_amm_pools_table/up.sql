CREATE TABLE concentrated_liquidity_amm_pools (
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    token0_address BYTEA NOT NULL,
    token0_decimals INTEGER NOT NULL,
    token1_address BYTEA NOT NULL,
    token1_decimals INTEGER NOT NULL,
    tick INTEGER NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
);