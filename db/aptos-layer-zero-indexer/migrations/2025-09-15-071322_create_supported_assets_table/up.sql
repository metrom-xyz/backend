CREATE TABLE supported_assets (
    chain_id INTEGER NOT NULL,
    asset BYTEA NOT NULL,
    PRIMARY KEY (chain_id, asset)
);