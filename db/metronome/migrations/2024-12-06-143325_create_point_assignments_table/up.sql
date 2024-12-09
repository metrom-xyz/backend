CREATE TABLE point_assignments (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    account BYTEA NOT NULL,
    amount NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, account),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0),
    CONSTRAINT account_length CHECK(LENGTH(account) = 20),
    CONSTRAINT positive_amount CHECK(amount >= 0)
);