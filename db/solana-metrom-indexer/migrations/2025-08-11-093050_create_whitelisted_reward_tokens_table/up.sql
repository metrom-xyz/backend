CREATE TABLE
    whitelisted_reward_tokens (
        chain_id INTEGER NOT NULL,
        "address" BYTEA NOT NULL,
        metrom_address BYTEA NOT NULL,
        minimum_rate NUMERIC NOT NULL,
        PRIMARY KEY (chain_id, "address"),
        CONSTRAINT fk_metrom FOREIGN KEY (chain_id, metrom_address) REFERENCES metroms (chain_id, "address"),
        CONSTRAINT fk_token FOREIGN KEY (chain_id, "address") REFERENCES tokens (chain_id, "address")
    );