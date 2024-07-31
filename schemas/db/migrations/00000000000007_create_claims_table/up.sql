CREATE TABLE claims (
    campaign_id BYTEA NOT NULL,
    token BYTEA NOT NULL,
    account BYTEA NOT NULL,
    amount NUMERIC NOT NULL,

    PRIMARY KEY (campaign_id, token, account),

    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id)
        REFERENCES campaigns(id),
    CONSTRAINT fk_token FOREIGN KEY (token)
        REFERENCES tokens(address),
    CONSTRAINT account_length CHECK(LENGTH(account) = 20),
    CONSTRAINT token_length CHECK(LENGTH(token) = 20),
    CONSTRAINT positive_amount CHECK(amount >= 0)
);