CREATE TABLE liquidity_changes (
    chain_id INTEGER NOT NULL,
    reserve_pool BYTEA NOT NULL,
    reserve_token BYTEA NOT NULL,
    position_id BYTEA NOT NULL,
    id BYTEA NOT NULL,
    "timestamp" TIMESTAMP(0) NOT NULL,
    debt BOOLEAN NOT NULL,
    account BYTEA NOT NULL,
    delta NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_reserve FOREIGN KEY (chain_id, reserve_pool, reserve_token) REFERENCES reserves(chain_id, "pool", token),
    CONSTRAINT fk_position FOREIGN KEY (chain_id, position_id) REFERENCES positions(chain_id, id)
);