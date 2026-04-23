CREATE TABLE
    claim_events (
        chain_id INTEGER NOT NULL,
        id BYTEA NOT NULL,
        transaction_hash BIGINT NOT NULL,
        metrom_address BYTEA NOT NULL,
        campaign_id BYTEA NOT NULL,
        token_address BYTEA NOT NULL,
        amount NUMERIC NOT NULL,
        receiver BYTEA NOT NULL,
        PRIMARY KEY (chain_id, id),
        CONSTRAINT fk_transaction FOREIGN KEY (chain_id, transaction_hash) REFERENCES transactions (chain_id, "hash"),
        CONSTRAINT fk_metrom FOREIGN KEY (chain_id, metrom_address) REFERENCES metroms (chain_id, "address"),
        CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES rewards_campaigns (chain_id, id),
        CONSTRAINT fk_token FOREIGN KEY (chain_id, token_address) REFERENCES tokens (chain_id, "address")
    );