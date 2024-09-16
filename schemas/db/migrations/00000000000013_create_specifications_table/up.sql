CREATE TABLE specifications (
    chain_id NUMERIC NOT NULL,
    campaign_id BYTEA NOT NULL,
    body JSONB NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0)
);