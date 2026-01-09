CREATE TABLE pools (
    chain_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    token_0 BYTEA NOT NULL,
    token_1 BYTEA NOT NULL,
    fee INTEGER NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT fk_token_a FOREIGN KEY (chain_id, token_0) REFERENCES tokens(chain_id, "address"),
    CONSTRAINT fk_token_b FOREIGN KEY (chain_id, token_1) REFERENCES tokens(chain_id, "address")
);