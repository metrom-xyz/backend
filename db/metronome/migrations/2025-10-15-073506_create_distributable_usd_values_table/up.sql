CREATE TABLE distributable_usd_prices (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    distributable_id INTEGER NOT NULL,
    inserted_at TIMESTAMP(0) DEFAULT now(),
    usd_price DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (chain_type, chain_id, campaign_id, inserted_at),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id),
    CONSTRAINT fk_distributable FOREIGN KEY (distributable_id) REFERENCES distributables(id)
);