CREATE TABLE positions (
    chain_id INTEGER NOT NULL,
    token BYTEA NOT NULL,
    debt BOOLEAN NOT NULL,
    account BYTEA NOT NULL,
    PRIMARY KEY (chain_id, token, debt, account),
    CONSTRAINT fk_reserve FOREIGN KEY (chain_id, token) REFERENCES reserves(chain_id, token)
);