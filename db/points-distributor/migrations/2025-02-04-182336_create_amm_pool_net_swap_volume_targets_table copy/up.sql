CREATE TABLE amm_pool_net_swap_volume_targets (
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    dex VARCHAR(32) NOT NULL,
    amm VARCHAR(32) NOT NULL,
    pool_id BYTEA NOT NULL,
    token_address BYTEA NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
);