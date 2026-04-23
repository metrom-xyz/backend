CREATE TABLE
    transactions (
        chain_id INTEGER NOT NULL,
        "hash" BIGINT NOT NULL,
        slot NUMERIC NOT NULL,
        "timestamp" TIMESTAMP(0) NOT NULL,
        fee_payer BYTEA NOT NULL,
        PRIMARY KEY (chain_id, "hash")
    );