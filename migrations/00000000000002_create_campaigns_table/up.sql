CREATE TABLE campaigns (
    chain_id NUMERIC NOT NULL,
    address BYTEA NOT NULL,
    target_chain_id NUMERIC NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    pool_address BYTEA NOT NULL,
    pool_tick NUMERIC,
    update_block_number NUMERIC,
    update_block_timestamp TIMESTAMP(0),
    amm CHARACTER VARYING(32),

    PRIMARY KEY (chain_id, address),

    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20),
    CONSTRAINT positive_target_chain_id CHECK (target_chain_id >= 0),
    CONSTRAINT pool_address_length CHECK (LENGTH(pool_address) = 20),
    CONSTRAINT positive_update_block_number CHECK (update_block_number >= 0)
);