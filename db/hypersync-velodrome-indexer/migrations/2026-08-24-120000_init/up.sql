CREATE TABLE checkpoints(
    chain_id INTEGER NOT NULL PRIMARY KEY,
    last_success_block_number BIGINT NOT NULL,
    last_updated TIMESTAMP,
    last_success_timestamp TIMESTAMP
);

CREATE TABLE tokens(
    chain_id INTEGER NOT NULL,
    "address" BYTEA NOT NULL,
    symbol VARCHAR(32) NOT NULL,
    "name" VARCHAR(32) NOT NULL,
    decimals INTEGER NOT NULL,
    PRIMARY KEY (chain_id, "address")
);

CREATE TABLE pools (
    chain_id INTEGER NOT NULL,
    "address" BYTEA NOT NULL,
    token_0 BYTEA NOT NULL,
    token_1 BYTEA NOT NULL,
    fee INTEGER NOT NULL,
    token_0_tvl NUMERIC NOT NULL,
    token_1_tvl NUMERIC NOT NULL,
    tick INTEGER NOT NULL,
    sqrt_price_x96 NUMERIC NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, "address")
);

CREATE TABLE pool_versions (
    chain_id INTEGER NOT NULL,
    pool_address BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    token_0_tvl NUMERIC NOT NULL,
    token_1_tvl NUMERIC NOT NULL,
    tick INTEGER NOT NULL,
    sqrt_price_x96 NUMERIC NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_address, block_number),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, "address")
);

CREATE TABLE ticks (
    chain_id INTEGER NOT NULL,
    pool_address BYTEA NOT NULL,
    id INTEGER NOT NULL,
    liquidity_gross NUMERIC NOT NULL,
    liquidity_net NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_address, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, "address")
);

CREATE TABLE tick_versions (
    chain_id INTEGER NOT NULL,
    pool_address BYTEA NOT NULL,
    tick_id INTEGER NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    liquidity_gross NUMERIC NOT NULL,
    liquidity_net NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_address, tick_id, block_number),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, "address"),
    CONSTRAINT fk_tick FOREIGN KEY (chain_id, pool_address, tick_id) REFERENCES ticks(chain_id, pool_address, id)
);

CREATE TABLE positions (
    chain_id INTEGER NOT NULL,
    pool_address BYTEA NOT NULL,
    id BYTEA NOT NULL,
    lower_tick INTEGER NOT NULL,
    upper_tick INTEGER NOT NULL,
    direct BOOLEAN NOT NULL,
    "owner" BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    tokenized_vault_id BYTEA,
    PRIMARY KEY (chain_id, pool_address, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, "address")
);

CREATE TABLE position_versions (
    chain_id INTEGER NOT NULL,
    pool_address BYTEA NOT NULL,
    position_id BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    "owner" BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_address, position_id, block_number),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, "address"),
    CONSTRAINT fk_position FOREIGN KEY (chain_id, pool_address, position_id) REFERENCES positions(chain_id, pool_address, id)
);

CREATE INDEX pool_versions_stale_data_idx ON pool_versions (chain_id, pool_address, "timestamp");
CREATE INDEX tick_versions_stale_data_idx ON tick_versions (chain_id, pool_address, tick_id, "timestamp");
CREATE INDEX position_versions_stale_data_idx ON position_versions (chain_id, pool_address, position_id, "timestamp");

CREATE TABLE alm_strategies (
    chain_id INTEGER NOT NULL,
    wrapper_address BYTEA NOT NULL,
    pool_address BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, wrapper_address),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, "address")
);

CREATE TABLE alm_strategy_versions (
    chain_id INTEGER NOT NULL,
    wrapper_address BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, wrapper_address, block_number),
    CONSTRAINT fk_strategy FOREIGN KEY (chain_id, wrapper_address) REFERENCES alm_strategies(chain_id, wrapper_address)
);

CREATE TABLE alm_strategy_positions (
    chain_id INTEGER NOT NULL,
    wrapper_address BYTEA NOT NULL,
    "owner" BYTEA NOT NULL,
    pool_address BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, wrapper_address, "owner"),
    CONSTRAINT fk_strategy FOREIGN KEY (chain_id, wrapper_address) REFERENCES alm_strategies(chain_id, wrapper_address)
);

CREATE TABLE alm_strategy_position_versions (
    chain_id INTEGER NOT NULL,
    wrapper_address BYTEA NOT NULL,
    "owner" BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    pool_address BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, wrapper_address, "owner", block_number),
    CONSTRAINT fk_position FOREIGN KEY (chain_id, wrapper_address, "owner") REFERENCES alm_strategy_positions(chain_id, wrapper_address, "owner")
);

CREATE INDEX alm_strategy_versions_stale_data_idx ON alm_strategy_versions (chain_id, wrapper_address, "timestamp");
CREATE INDEX alm_strategy_position_versions_stale_data_idx ON alm_strategy_position_versions (chain_id, wrapper_address, "owner", "timestamp");

CREATE TABLE indexing_checkpoints (
    chain_id           INTEGER   NOT NULL,
    pool_address       BYTEA     NOT NULL,
    last_indexed_block BIGINT    NOT NULL DEFAULT 0,
    registered_at      TIMESTAMP NOT NULL DEFAULT NOW(),
    active             BOOLEAN   NOT NULL DEFAULT TRUE,
    PRIMARY KEY (chain_id, pool_address)
);

CREATE TABLE indexing_tasks (
    chain_id     INTEGER   NOT NULL,
    pool_address BYTEA     NOT NULL,
    campaign_id  BYTEA     NOT NULL,
    from_time    TIMESTAMP NOT NULL,
    to_time      TIMESTAMP NOT NULL,
    PRIMARY KEY (chain_id, pool_address, campaign_id),
    CONSTRAINT fk_checkpoint FOREIGN KEY (chain_id, pool_address)
        REFERENCES indexing_checkpoints (chain_id, pool_address)
);

CREATE INDEX indexing_tasks_by_pool ON indexing_tasks (chain_id, pool_address);
