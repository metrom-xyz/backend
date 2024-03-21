CREATE TABLE position_states (
    chain_id NUMERIC NOT NULL,
    campaign_address BYTEA NOT NULL,
    owner BYTEA NOT NULL,
    direct BOOLEAN NOT NULL,
    lower_tick NUMERIC NOT NULL,
    upper_tick NUMERIC NOT NULL,
    liquidity NUMERIC NOT NULL,
    weight NUMERIC NOT NULL,

    PRIMARY KEY (chain_id, campaign_address, owner, direct, lower_tick, upper_tick),
    CONSTRAINT campaign_fk FOREIGN KEY (chain_id, campaign_address) REFERENCES campaigns(chain_id, address) ON DELETE CASCADE,
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT campaign_address_length CHECK (LENGTH(campaign_address) = 20),
    CONSTRAINT owner_length CHECK(LENGTH(owner) = 20),
    CONSTRAINT valid_ticks CHECK(lower_tick < upper_tick),
    CONSTRAINT positive_liquidity CHECK(liquidity >= 0),
    CONSTRAINT positive_weight CHECK(weight >= 0)
);