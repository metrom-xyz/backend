CREATE TABLE metroms(
    chain_id INTEGER NOT NULL,
    "address" BYTEA NOT NULL,
    transaction_version BIGINT NOT NULL,
    PRIMARY KEY (chain_id, "address"),
    CONSTRAINT fk_transaction FOREIGN KEY (chain_id, transaction_version) REFERENCES transactions(chain_id, "version")
);