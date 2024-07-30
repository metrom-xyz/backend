CREATE TABLE campaigns (
    id BYTEA PRIMARY KEY,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    pool_address BYTEA NOT NULL,
    tick NUMERIC,
    valid BOOLEAN NOT NULL,
    created_at TIMESTAMP(0) NOT NULL,
    updated_at TIMESTAMP(0),
    snapshotted_at TIMESTAMP(0),

    CONSTRAINT fk_pool FOREIGN KEY (pool_address)
        REFERENCES pools(address),
    CONSTRAINT id_length CHECK (LENGTH(id) = 32),
    CONSTRAINT pool_address_length CHECK (LENGTH(pool_address) = 20),
    CONSTRAINT consistent_period CHECK ("from" < "to")
);