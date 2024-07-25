CREATE TABLE rewards (
    campaign_id BYTEA NOT NULL,
    token BYTEA NOT NULL,
    amount NUMERIC NOT NULL,

    PRIMARY KEY (campaign_id, token),

    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id)
        REFERENCES campaigns(id) ON DELETE CASCADE,
    CONSTRAINT token_length CHECK(LENGTH(token) = 20),
    CONSTRAINT positive_amount CHECK(amount >= 0)
);