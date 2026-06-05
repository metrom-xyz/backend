CREATE TABLE points_campaigns (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    metrom_package_id BYTEA NOT NULL,
    "owner" BYTEA NOT NULL,
    creation_timestamp TIMESTAMP(0) NOT NULL,
    creation_tx_digest BYTEA NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    kind INTEGER NOT NULL,
    "data" BYTEA NOT NULL,
    specification_hash BYTEA,
    points NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_metrom FOREIGN KEY (chain_id, metrom_package_id)
        REFERENCES metroms(chain_id, package_id),
    CONSTRAINT fk_transaction FOREIGN KEY (chain_id, creation_tx_digest)
        REFERENCES transactions(chain_id, tx_digest)
);
