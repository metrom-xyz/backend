CREATE TABLE metroms (
    chain_id INTEGER NOT NULL,
    package_id BYTEA NOT NULL,
    initialization_tx_digest BYTEA NOT NULL,
    PRIMARY KEY (chain_id, package_id),
    CONSTRAINT fk_transaction FOREIGN KEY (chain_id, initialization_tx_digest)
        REFERENCES transactions(chain_id, tx_digest)
);
