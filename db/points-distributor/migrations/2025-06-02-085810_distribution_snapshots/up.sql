CREATE TABLE distribution_snapshots (
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    timestamp TIMESTAMP(0) NOT NULL,
    account BYTEA NOT NULL,
    amount DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, timestamp),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
);