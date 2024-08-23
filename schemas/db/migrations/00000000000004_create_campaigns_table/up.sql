CREATE TABLE campaigns (
    chain_id NUMERIC NOT NULL,
    id BYTEA NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    pool_address BYTEA NOT NULL,
    tick NUMERIC,
    valid BOOLEAN NOT NULL,
    created_at TIMESTAMP(0) NOT NULL,
    updated_at TIMESTAMP(0),
    snapshotted_at TIMESTAMP(0),
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_pool FOREIGN KEY (chain_id, pool_address) REFERENCES pools(chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT id_length CHECK (LENGTH(id) = 32),
    CONSTRAINT pool_address_length CHECK (LENGTH(pool_address) = 20),
    CONSTRAINT consistent_period CHECK ("from" < "to")
);