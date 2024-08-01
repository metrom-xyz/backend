CREATE TABLE token_price_measurements (
    id SERIAL PRIMARY KEY,
    token_address BYTEA NOT NULL,
    measured_at TIMESTAMP(0) NOT NULL,
    price NUMERIC NOT NULL
);

GRANT SELECT, INSERT, UPDATE, DELETE ON token_price_measurements TO kpi_tracker;

GRANT SELECT ON token_price_measurements TO api;
