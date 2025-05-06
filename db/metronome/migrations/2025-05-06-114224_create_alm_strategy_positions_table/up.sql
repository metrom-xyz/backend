CREATE TABLE alm_strategy_positions(
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    owner BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    strategy_id BYTEA NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, owner),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0),
    CONSTRAINT owner_length CHECK(LENGTH(owner) = 20),
    CONSTRAINT positive_liquidity CHECK(liquidity >= 0)
);