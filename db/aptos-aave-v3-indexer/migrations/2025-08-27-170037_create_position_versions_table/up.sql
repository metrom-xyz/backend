CREATE TABLE position_versions (
    chain_id INTEGER NOT NULL,
    position_id BYTEA NOT NULL,
    block_number NUMERIC NOT NULL,
    balance NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, position_id, block_number),
    CONSTRAINT fk_position FOREIGN KEY (chain_id, position_id) REFERENCES positions(chain_id, id)
);