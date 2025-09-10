CREATE TABLE alm_strategy_positions(
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    owner BYTEA NOT NULL,
    last_accrued_at TIMESTAMP(0) NOT NULL,
    liquidity NUMERIC NOT NULL,
    strategy_id BYTEA NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, owner),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
);