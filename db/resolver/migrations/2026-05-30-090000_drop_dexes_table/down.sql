CREATE TABLE dexes (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    dex_id TEXT NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY (chain_type, chain_id, dex_id),
    CONSTRAINT positive_chain_id CHECK (chain_id >= 0)
);
