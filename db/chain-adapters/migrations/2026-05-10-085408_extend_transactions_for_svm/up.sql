ALTER TABLE transactions ALTER COLUMN nonce DROP NOT NULL;
ALTER TABLE transactions ADD COLUMN last_valid_block_height BIGINT;
