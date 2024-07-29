CREATE TABLE pools (
    campaign_id BYTEA NOT NULL,
    address BYTEA NOT NULL,
    amm CHARACTER VARYING(32) NOT NULL,
    tick NUMERIC,

    PRIMARY KEY (campaign_id, address),

    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id)
        REFERENCES campaigns(id) ON DELETE CASCADE,
    CONSTRAINT address_length CHECK (LENGTH(address) = 20)
);