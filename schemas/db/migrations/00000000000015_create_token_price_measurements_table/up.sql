CREATE TABLE token_price_measurements (
    token_address BYTEA PRIMARY KEY,
    measured_at TIMESTAMP(0) NOT NULL,
    price NUMERIC NOT NULL,

    CONSTRAINT token_address_length CHECK(LENGTH(token_address) = 20),
    CONSTRAINT positive_price CHECK(price >= 0)
);

GRANT SELECT, INSERT, UPDATE, DELETE ON token_price_measurements TO kpi_tracker;

GRANT SELECT ON token_price_measurements TO api;
