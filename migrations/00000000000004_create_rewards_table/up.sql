CREATE TABLE rewards (
    chain_id NUMERIC NOT NULL,
    campaign_address BYTEA NOT NULL,
    token BYTEA NOT NULL,
    amount NUMERIC NOT NULL,

    PRIMARY KEY (chain_id, campaign_address),

    CONSTRAINT fk_campaign 
        FOREIGN KEY (chain_id, campaign_address)
            REFERENCES campaigns(chain_id, address)
                ON DELETE CASCADE,
    CONSTRAINT token_length CHECK(LENGTH(token) = 20),
    CONSTRAINT positive_amount CHECK(amount >= 0)
);