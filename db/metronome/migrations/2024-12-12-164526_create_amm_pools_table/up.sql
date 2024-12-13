CREATE TABLE amm_pools (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    address BYTEA NOT NULL,
    dex VARCHAR(64) NOT NULL,
    amm VARCHAR(64) NOT NULL,
    tick NUMERIC,
    PRIMARY KEY (chain_id, campaign_id, address),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20)
);