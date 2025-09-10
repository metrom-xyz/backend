CREATE TABLE full_range_liquidity_amm_pool_tokens (
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    address BYTEA NOT NULL,
    tvl DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
);