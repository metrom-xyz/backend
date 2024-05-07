CREATE TABLE pools (
    campaign_chain_id NUMERIC NOT NULL,
    campaign_id BYTEA NOT NULL,
    chain_id NUMERIC NOT NULL,
    address BYTEA NOT NULL,
    tick NUMERIC,
    amm CHARACTER VARYING(32),

    PRIMARY KEY (chain_id, campaign_id, address),

    CONSTRAINT fk_campaign 
        FOREIGN KEY (campaign_chain_id, campaign_id)
            REFERENCES campaigns(chain_id, id)
                ON DELETE CASCADE,
    CONSTRAINT address_length CHECK (LENGTH(address) = 20),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0)
);