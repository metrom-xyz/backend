CREATE TABLE ticks (
    chain_id INTEGER NOT NULL,
    pool_address BYTEA NOT NULL,
    id INTEGER NOT NULL,
    liquidity_gross NUMERIC NOT NULL,
    liquidity_net NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, pool_address, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, "address")
);