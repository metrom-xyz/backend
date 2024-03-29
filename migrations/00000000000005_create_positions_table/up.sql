CREATE TABLE positions (
    chain_id NUMERIC NOT NULL,
    campaign_address BYTEA NOT NULL,
    subgraph_id BYTEA NOT NULL,
    owner BYTEA NOT NULL,
    direct BOOLEAN NOT NULL,
    lower_tick NUMERIC NOT NULL,
    upper_tick NUMERIC NOT NULL,
    liquidity NUMERIC NOT NULL,
    weight NUMERIC NOT NULL,
    update_block NUMERIC NOT NULL,

    PRIMARY KEY (chain_id, campaign_address, subgraph_id),

    CONSTRAINT fk_campaign 
        FOREIGN KEY (chain_id, campaign_address)
            REFERENCES campaigns(chain_id, address) 
                ON DELETE CASCADE,
    CONSTRAINT owner_length CHECK(LENGTH(owner) = 20),
    CONSTRAINT valid_ticks CHECK(lower_tick < upper_tick),
    CONSTRAINT positive_liquidity CHECK(liquidity >= 0),
    CONSTRAINT positive_weight CHECK(weight >= 0),
    CONSTRAINT positive_update_block CHECK(update_block >= 0)
);