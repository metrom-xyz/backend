CREATE TABLE api_data (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    inserted_at TIMESTAMP(0) DEFAULT now(),
    apr DOUBLE PRECISION NOT NULL,
    usd_tvl DOUBLE PRECISION NOT NULL,
    daily_usd_rewards DOUBLE PRECISION,
    daily_points_per_1k DOUBLE PRECISION,
    PRIMARY KEY (chain_type, chain_id, campaign_id, inserted_at),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id)
);