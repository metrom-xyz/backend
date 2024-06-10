CREATE TABLE whitelisted_accounts (
    campaign_id BYTEA NOT NULL,
    address BYTEA NOT NULL,

    PRIMARY KEY (campaign_id, address),

    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id)
        REFERENCES campaigns(id) ON DELETE CASCADE,
    CONSTRAINT address_length CHECK (LENGTH(address) = 20)
);