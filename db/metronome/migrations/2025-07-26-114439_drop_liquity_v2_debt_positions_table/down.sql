CREATE TABLE liquity_v2_debt_positions (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    id BYTEA NOT NULL,
    owner BYTEA NOT NULL,
    debt NUMERIC NOT NULL,
    PRIMARY KEY (chain_type, chain_id, campaign_id, id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id)
);