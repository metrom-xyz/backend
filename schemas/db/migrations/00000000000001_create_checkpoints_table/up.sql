CREATE TABLE checkpoints (
    chain_id NUMERIC NOT NULL,
    id NUMERIC NOT NULL,
    block_number NUMERIC NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0),
    CONSTRAINT positive_block_number CHECK(block_number >= 0)
);