CREATE TABLE campaigns (
    chain_id NUMERIC NOT NULL,
    address BYTEA NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    creation_block NUMERIC NOT NULL,
    update_block NUMERIC,
    amm CHARACTER VARYING(32),
    epoch_tx_hash BYTEA,

    PRIMARY KEY (chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20),
    CONSTRAINT positive_creation_block CHECK (creation_block >= 0),
    CONSTRAINT positive_update_block CHECK (update_block >= 0)
);