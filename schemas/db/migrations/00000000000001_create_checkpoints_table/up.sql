CREATE TABLE checkpoints (
    id INTEGER PRIMARY KEY,
    block_number NUMERIC NOT NULL,

    CONSTRAINT positive_block_number CHECK(block_number >= 0)
);