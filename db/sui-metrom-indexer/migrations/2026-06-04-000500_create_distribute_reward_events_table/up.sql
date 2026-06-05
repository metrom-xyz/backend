CREATE TABLE distribute_reward_events (
    chain_id INTEGER NOT NULL,
    tx_digest BYTEA NOT NULL,
    event_seq BIGINT NOT NULL,
    metrom_package_id BYTEA NOT NULL,
    campaign_id BYTEA NOT NULL,
    "root" BYTEA NOT NULL,
    data_hash BYTEA NOT NULL,
    PRIMARY KEY (chain_id, tx_digest, event_seq),
    CONSTRAINT fk_transaction FOREIGN KEY (chain_id, tx_digest)
        REFERENCES transactions(chain_id, tx_digest),
    CONSTRAINT fk_metrom FOREIGN KEY (chain_id, metrom_package_id)
        REFERENCES metroms(chain_id, package_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id)
        REFERENCES rewards_campaigns(chain_id, id)
);
