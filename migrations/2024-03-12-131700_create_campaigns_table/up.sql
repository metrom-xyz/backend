CREATE TABLE campaigns (
    address BYTEA NOT NULL,
    chain_id INTEGER NOT NULL,
    from_ts TIMESTAMP(0) NOT NULL,
    to_ts TIMESTAMP(0) NOT NULL,
    amm CHARACTER VARYING(32) NOT NULL,
    pool BYTEA NOT NULL,
    last_update_block INTEGER,
    last_epoch_block INTEGER,
    epoch_tx_hash BYTEA,

    PRIMARY KEY(address, chain_id),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20),
    CONSTRAINT pool_length CHECK (LENGTH(pool) = 20),
    CONSTRAINT last_epoch_tx_hash_length CHECK (LENGTH(epoch_tx_hash) = 32)
);