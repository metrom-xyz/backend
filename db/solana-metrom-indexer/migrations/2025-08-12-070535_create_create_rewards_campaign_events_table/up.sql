CREATE TABLE
    create_rewards_campaign_events (
        chain_id INTEGER NOT NULL,
        id BYTEA NOT NULL,
        transaction_hash BIGINT NOT NULL,
        metrom_address BYTEA NOT NULL,
        campaign_id BYTEA NOT NULL,
        creation_slot BIGINT NOT NULL,
        "owner" BYTEA NOT NULL,
        "from" TIMESTAMP(0) NOT NULL,
        "to" TIMESTAMP(0) NOT NULL,
        kind INTEGER NOT NULL,
        "data" BYTEA NOT NULL,
        specification_hash BYTEA,
        token_address BYTEA NOT NULL,
        amount NUMERIC NOT NULL,
        fee NUMERIC NOT NULL,
        PRIMARY KEY (chain_id, id),
        CONSTRAINT fk_transaction FOREIGN KEY (chain_id, transaction_hash) REFERENCES transactions (chain_id, "hash"),
        CONSTRAINT fk_metrom FOREIGN KEY (chain_id, metrom_address) REFERENCES metroms (chain_id, "address"),
        CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES rewards_campaigns (chain_id, id)
    );