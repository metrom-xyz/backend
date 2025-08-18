CREATE TABLE rewards(
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    token_address BYTEA NOT NULL,
    amount NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, token_address),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES rewards_campaigns(chain_id, id),
    CONSTRAINT fk_token FOREIGN KEY (chain_id, token_address) REFERENCES tokens(chain_id, "address")
);