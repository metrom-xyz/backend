CREATE TABLE positions (
    campaign_id BYTEA NOT NULL,
    id BYTEA NOT NULL,
    owner BYTEA NOT NULL,
    direct BOOLEAN NOT NULL,
    lower_tick NUMERIC NOT NULL,
    upper_tick NUMERIC NOT NULL,
    liquidity NUMERIC NOT NULL,

    PRIMARY KEY (campaign_id, id),

    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id)
        REFERENCES campaigns(id) ON DELETE CASCADE,
    CONSTRAINT owner_length CHECK(LENGTH(owner) = 20),
    CONSTRAINT valid_ticks CHECK(lower_tick < upper_tick),
    CONSTRAINT positive_liquidity CHECK(liquidity >= 0)
);