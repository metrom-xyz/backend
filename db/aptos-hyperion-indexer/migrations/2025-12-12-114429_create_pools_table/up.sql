CREATE TABLE pools (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    token_a BYTEA NOT NULL,
    token_b BYTEA NOT NULL,
    fee INTEGER NOT NULL,
    token_a_tvl NUMERIC NOT NULL,
    token_b_tvl NUMERIC NOT NULL,
    tick INTEGER NOT NULL,
    sqrt_price_x64 NUMERIC NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_token_a FOREIGN KEY (chain_id, token_a) REFERENCES tokens(chain_id, "address"),
    CONSTRAINT fk_token_b FOREIGN KEY (chain_id, token_b) REFERENCES tokens(chain_id, "address")
);