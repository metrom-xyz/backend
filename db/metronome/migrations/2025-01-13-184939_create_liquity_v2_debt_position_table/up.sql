CREATE TABLE liquity_v2_debt_positions (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    id BYTEA NOT NULL,
    owner BYTEA NOT NULL,
    debt NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0),
    CONSTRAINT owner_length CHECK(LENGTH(owner) = 20),
    CONSTRAINT positive_debt CHECK(liquidity >= 0)
);