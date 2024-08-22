CREATE TABLE claims (
    chain_id NUMERIC NOT NULL,
    campaign_id BYTEA NOT NULL,
    token BYTEA NOT NULL,
    account BYTEA NOT NULL,
    amount NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, token, account),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT fk_token FOREIGN KEY (chain_id, token) REFERENCES tokens(chain_id, address),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0),
    CONSTRAINT account_length CHECK(LENGTH(account) = 20),
    CONSTRAINT token_length CHECK(LENGTH(token) = 20),
    CONSTRAINT positive_amount CHECK(amount >= 0)
);