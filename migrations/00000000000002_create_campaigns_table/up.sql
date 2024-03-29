CREATE TABLE campaigns (
    chain_id NUMERIC NOT NULL,
    address BYTEA NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    pool_address BYTEA NOT NULL,
    pool_tick NUMERIC,
    update_block NUMERIC,
    amm CHARACTER VARYING(32),
    epoch_tx_hash BYTEA,

    PRIMARY KEY (chain_id, address),

    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20),
    CONSTRAINT pool_address_length CHECK (LENGTH(pool_address) = 20),
    CONSTRAINT positive_pool_tick CHECK (pool_tick >= 0),
    CONSTRAINT positive_update_block CHECK (update_block >= 0),
    CONSTRAINT epoch_tx_hash_length CHECK (LENGTH(epoch_tx_hash) = 32)
);