CREATE TABLE tokens (
    chain_id NUMERIC NOT NULL,
    address BYTEA NOT NULL,
    decimals NUMERIC NOT NULL,
    symbol CHARACTER VARYING(64) NOT NULL,
    name CHARACTER VARYING(64) NOT NULL,
    PRIMARY KEY (chain_id, address),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0),
    CONSTRAINT address_length CHECK (LENGTH(address) = 20),
    CONSTRAINT positive_decimals CHECK (decimals >= 0)
);