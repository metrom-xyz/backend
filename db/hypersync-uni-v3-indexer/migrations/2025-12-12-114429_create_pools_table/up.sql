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