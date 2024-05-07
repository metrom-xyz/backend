CREATE TABLE campaigns (
    chain_id NUMERIC NOT NULL,
    id BYTEA NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    update_block_number NUMERIC,
    update_block_timestamp TIMESTAMP(0),
    snapshot_block_timestamp TIMESTAMP(0),

    PRIMARY KEY (chain_id, id),

    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT id_length CHECK (LENGTH(id) = 32),
    CONSTRAINT positive_update_block_number CHECK (update_block_number >= 0)
);