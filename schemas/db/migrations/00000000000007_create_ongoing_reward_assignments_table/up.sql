CREATE TABLE ongoing_reward_assignments (
    campaign_id BYTEA NOT NULL,
    account BYTEA NOT NULL,
    token BYTEA NOT NULL,
    amount NUMERIC NOT NULL,

    PRIMARY KEY (campaign_id, account, token),

    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id)
        REFERENCES campaigns(id) ON DELETE CASCADE,
    CONSTRAINT account_length CHECK(LENGTH(account) = 20),
    CONSTRAINT token_length CHECK(LENGTH(token) = 20),
    CONSTRAINT positive_amount CHECK(amount >= 0)
);