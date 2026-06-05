CREATE TABLE create_rewards_campaign_events (
    chain_id INTEGER NOT NULL,
    tx_digest BYTEA NOT NULL,
    event_seq BIGINT NOT NULL,
    metrom_package_id BYTEA NOT NULL,
    campaign_id BYTEA NOT NULL,
    "owner" BYTEA NOT NULL,
    creation_timestamp TIMESTAMP(0) NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    kind INTEGER NOT NULL,
    "data" BYTEA NOT NULL,
    specification_hash BYTEA,
    reward_token BYTEA NOT NULL,
    reward_amount NUMERIC NOT NULL,
    reward_fee NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, tx_digest, event_seq),
    CONSTRAINT fk_transaction FOREIGN KEY (chain_id, tx_digest)
        REFERENCES transactions(chain_id, tx_digest),
    CONSTRAINT fk_metrom FOREIGN KEY (chain_id, metrom_package_id)
        REFERENCES metroms(chain_id, package_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id)
        REFERENCES rewards_campaigns(chain_id, id),
    CONSTRAINT fk_reward_token FOREIGN KEY (chain_id, reward_token)
        REFERENCES tokens(chain_id, "address")
);
