CREATE TABLE tokens (
    address BYTEA PRIMARY KEY,
    decimals NUMERIC NOT NULL,
    symbol CHARACTER VARYING(64) NOT NULL,
    name CHARACTER VARYING(64) NOT NULL,

    CONSTRAINT address_length CHECK (LENGTH(address) = 20),
    CONSTRAINT positive_decimals CHECK (decimals > 0)
);