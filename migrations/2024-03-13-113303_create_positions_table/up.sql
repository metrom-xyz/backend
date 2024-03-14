CREATE TABLE positions (
    pool BYTEA NOT NULL,
    chain_id INTEGER NOT NULL,
    subgraph_id BYTEA NOT NULL,
    direct BOOLEAN NOT NULL,
    lower_tick INTEGER NOT NULL,
    upper_tick INTEGER NOT NULL,
    liquidity NUMERIC NOT NULL,
    last_update_block INTEGER NOT NULL,
    weight NUMERIC NOT NULL,

    PRIMARY KEY(pool, chain_id, subgraph_id),
    CONSTRAINT pool_length CHECK (LENGTH(pool) = 20),
    CONSTRAINT valid_ticks CHECK (lower_tick < upper_tick),
    CONSTRAINT positive_liquidity CHECK (liquidity > 0),
    CONSTRAINT positive_weight CHECK (weight > 0)
);