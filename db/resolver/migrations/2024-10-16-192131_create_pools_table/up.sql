CREATE TABLE pools (
    chain_id INTEGER NOT NULL,
    address BYTEA NOT NULL,
    dex VARCHAR(64) NOT NULL,
    amm VARCHAR(64) NOT NULL,
    fee DOUBLE PRECISION,
    PRIMARY KEY (chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20)
);