CREATE TABLE campaigns (
    id BYTEA NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    valid BOOLEAN NOT NULL,
    created_at TIMESTAMP(0) NOT NULL,
    updated_at TIMESTAMP(0),
    snapshotted_at TIMESTAMP(0),

    PRIMARY KEY (id),

    CONSTRAINT id_length CHECK (LENGTH(id) = 32)
);