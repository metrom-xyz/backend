CREATE TABLE checkpoints (
    chain_id NUMERIC PRIMARY KEY,
    block_number NUMERIC NOT NULL,

    CONSTRAINT positive_chain_id CHECK(chain_id >= 0),
    CONSTRAINT positive_block_number CHECK(block_number >= 0)
);