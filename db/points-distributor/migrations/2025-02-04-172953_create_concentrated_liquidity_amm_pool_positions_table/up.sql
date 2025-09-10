CREATE TABLE concentrated_liquidity_amm_pool_positions (
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    owner BYTEA NOT NULL,
    last_accrued_at TIMESTAMP(0) NOT NULL,
    weight DOUBLE PRECISION NOT NULL,
    minimum_weight DOUBLE PRECISION NOT NULL,
    lower_tick INTEGER NOT NULL,
    upper_tick INTEGER NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
);