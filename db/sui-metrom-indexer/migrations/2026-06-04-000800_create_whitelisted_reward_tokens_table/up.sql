CREATE TABLE whitelisted_reward_tokens (
    chain_id INTEGER NOT NULL,
    metrom_package_id BYTEA NOT NULL,
    token BYTEA NOT NULL,
    minimum_rate NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, metrom_package_id, token),
    CONSTRAINT fk_metrom FOREIGN KEY (chain_id, metrom_package_id)
        REFERENCES metroms(chain_id, package_id),
    CONSTRAINT fk_token FOREIGN KEY (chain_id, token)
        REFERENCES tokens(chain_id, "address")
);
