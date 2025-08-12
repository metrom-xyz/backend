CREATE TABLE create_points_campaigns_events(
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    transaction_version BIGINT NOT NULL,
    metrom_address BYTEA NOT NULL,
    campaign_id BYTEA NOT NULL,
    creation_block_number BIGINT NOT NULL,
    "owner" BYTEA NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    kind INTEGER NOT NULL,
    "data" BYTEA NOT NULL,
    specification_hash BYTEA NOT NULL,
    points NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_transaction FOREIGN KEY (chain_id, transaction_version) REFERENCES transactions(chain_id, "version"),
    CONSTRAINT fk_metrom FOREIGN KEY (chain_id, metrom_address) REFERENCES metroms(chain_id, "address"),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES rewards_campaigns(chain_id, id)
);