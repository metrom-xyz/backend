CREATE TABLE pool_states (
    chain_id NUMERIC NOT NULL,
    campaign_address BYTEA NOT NULL,
    address BYTEA NOT NULL,
    tick NUMERIC NOT NULL,
    
    PRIMARY KEY (chain_id, campaign_address),
    CONSTRAINT campaign_fk FOREIGN KEY (chain_id, campaign_address) REFERENCES campaigns(chain_id, address) ON DELETE CASCADE,
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT campaign_address_length CHECK (LENGTH(campaign_address) = 20),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20)
);