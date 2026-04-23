CREATE TABLE
    points_campaigns (
        chain_id INTEGER NOT NULL,
        id BYTEA NOT NULL,
        metrom_address BYTEA NOT NULL,
        creation_timestamp TIMESTAMP(0) NOT NULL,
        creation_block_number BIGINT NOT NULL,
        "owner" BYTEA NOT NULL,
        "from" TIMESTAMP(0) NOT NULL,
        "to" TIMESTAMP(0) NOT NULL,
        kind INTEGER NOT NULL,
        "data" BYTEA NOT NULL,
        specification_hash BYTEA,
        points NUMERIC NOT NULL,
        PRIMARY KEY (chain_id, id),
        CONSTRAINT fk_metrom FOREIGN KEY (chain_id, metrom_address) REFERENCES metroms (chain_id, "address")
    );