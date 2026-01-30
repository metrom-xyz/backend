CREATE TABLE positions (
    chain_id INTEGER NOT NULL,
    vault_id BYTEA NOT NULL,
    "owner" BYTEA NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, vault_id, "owner"),
    CONSTRAINT fk_vault FOREIGN KEY (chain_id, vault_id) REFERENCES vaults(chain_id, id)
);