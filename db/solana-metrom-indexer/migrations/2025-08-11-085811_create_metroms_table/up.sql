CREATE TABLE
    metroms (
        chain_id INTEGER NOT NULL,
        "address" BYTEA NOT NULL,
        transaction_hash BYTEA NOT NULL,
        fee INT NOT NULL,
        PRIMARY KEY (chain_id, "address"),
        CONSTRAINT fk_transaction FOREIGN KEY (chain_id, transaction_hash) REFERENCES transactions (chain_id, "hash")
    );