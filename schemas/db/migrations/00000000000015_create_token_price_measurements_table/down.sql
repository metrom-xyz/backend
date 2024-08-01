REVOKE SELECT ON token_price_measurements FROM api;

REVOKE SELECT, INSERT, UPDATE, DELETE ON token_price_measurements FROM kpi_tracker;

DROP TABLE token_price_measurements;
