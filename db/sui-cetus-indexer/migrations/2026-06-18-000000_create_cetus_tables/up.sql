CREATE TABLE tokens (
    chain_id INTEGER NOT NULL,
    address BYTEA NOT NULL,
    decimals INTEGER NOT NULL,
    symbol TEXT NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY (chain_id, address)
);

CREATE TABLE pools (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    token_a BYTEA NOT NULL,
    token_b BYTEA NOT NULL,
    fee_rate INTEGER NOT NULL,
    tick_spacing INTEGER NOT NULL,
    snapshot_checkpoint BIGINT NOT NULL,
    tick INTEGER NOT NULL,
    sqrt_price NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id)
);

CREATE TABLE positions (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    id BYTEA NOT NULL,
    lower_tick INTEGER NOT NULL,
    upper_tick INTEGER NOT NULL,
    "owner" BYTEA,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_id, id)
);

CREATE TABLE liquidity_events (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    position_id BYTEA NOT NULL,
    event_id BYTEA NOT NULL,
    event_timestamp TIMESTAMP NOT NULL,
    lower_tick INTEGER NOT NULL,
    upper_tick INTEGER NOT NULL,
    liquidity_delta NUMERIC NOT NULL,
    after_liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_id, event_id)
);

CREATE TABLE swap_events (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    event_id BYTEA NOT NULL,
    event_timestamp TIMESTAMP NOT NULL,
    after_sqrt_price NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_id, event_id)
);

CREATE TABLE indexing_tasks (
    chain_id INTEGER NOT NULL,
    pool_id BYTEA NOT NULL,
    campaign_id BYTEA NOT NULL,
    from_time TIMESTAMP NOT NULL,
    to_time TIMESTAMP NOT NULL,
    PRIMARY KEY (chain_id, pool_id, campaign_id)
);
