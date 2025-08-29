CREATE TABLE position_versions (
    chain_id INTEGER NOT NULL,
    token BYTEA NOT NULL,
    debt BOOLEAN NOT NULL,
    account BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    balance NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, token, debt, account, block_number),
    CONSTRAINT fk_position FOREIGN KEY (chain_id, token, debt, account) REFERENCES positions(chain_id, token, debt, account)
);