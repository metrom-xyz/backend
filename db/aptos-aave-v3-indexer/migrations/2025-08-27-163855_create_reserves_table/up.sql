CREATE TABLE reserves (
    chain_id INTEGER NOT NULL,
    "pool" BYTEA NOT NULL,
    token BYTEA NOT NULL,
    a_token BYTEA NOT NULL,
    v_token BYTEA NOT NULL,
    PRIMARY KEY (chain_id, "pool", token),
    CONSTRAINT fk_token FOREIGN KEY (chain_id, token) REFERENCES tokens(chain_id, "address"),
    CONSTRAINT fk_a_token FOREIGN KEY (chain_id, a_token) REFERENCES tokens(chain_id, "address"),
    CONSTRAINT fk_v_token FOREIGN KEY (chain_id, v_token) REFERENCES tokens(chain_id, "address")
);