CREATE TABLE liquity_v2_collateral_positions (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    id BYTEA NOT NULL,
    owner BYTEA NOT NULL,
    token_address BYTEA NOT NULL,
    deposited NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0),
    CONSTRAINT owner_length CHECK(LENGTH(owner) = 20),
    CONSTRAINT token_address_length CHECK(LENGTH(token_address) = 20),
    CONSTRAINT positive_deposited CHECK(deposited >= 0)
);