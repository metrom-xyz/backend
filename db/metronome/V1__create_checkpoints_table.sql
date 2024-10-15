CREATE TABLE checkpoints (
    chain_id INTEGER NOT NULL,
    id INTEGER NOT NULL,
    block_number BIGINT NOT NULL,
    PRIMARY KEY (chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0),
    CONSTRAINT positive_block_number CHECK(block_number >= 0)
);