CREATE TABLE rewards (
    chain_id NUMERIC NOT NULL,
    campaign_id BYTEA NOT NULL,
    token BYTEA NOT NULL,
    amount NUMERIC NOT NULL,
    recoverable NUMERIC NOT NULL,

    PRIMARY KEY (chain_id, campaign_id, token),

    CONSTRAINT fk_campaign 
        FOREIGN KEY (chain_id, campaign_id)
            REFERENCES campaigns(chain_id, id)
                ON DELETE CASCADE,
    CONSTRAINT token_length CHECK(LENGTH(token) = 20),
    CONSTRAINT positive_amount CHECK(amount >= 0),
    CONSTRAINT positive_recoverable CHECK(recoverable >= 0)
);