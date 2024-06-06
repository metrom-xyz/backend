CREATE TABLE campaigns (
    chain_id NUMERIC NOT NULL,
    id BYTEA NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    valid BOOLEAN NOT NULL,
    updated_at TIMESTAMP(0),
    snapshotted_at TIMESTAMP(0),

    PRIMARY KEY (chain_id, id),

    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT id_length CHECK (LENGTH(id) = 32)
);