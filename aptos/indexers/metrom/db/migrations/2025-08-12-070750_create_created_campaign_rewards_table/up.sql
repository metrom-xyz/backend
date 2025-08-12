CREATE TABLE created_campaigns_rewards(
    chain_id INTEGER NOT NULL,
    event_id BYTEA NOT NULL,
    token_address BYTEA NOT NULL,
    amount NUMERIC NOT NULL,
    fee NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, event_id, token_address),
    CONSTRAINT fk_event FOREIGN KEY (chain_id, event_id) REFERENCES create_rewards_campaigns_events(chain_id, id),
    CONSTRAINT fk_token FOREIGN KEY (chain_id, token_address) REFERENCES tokens(chain_id, "address")
);