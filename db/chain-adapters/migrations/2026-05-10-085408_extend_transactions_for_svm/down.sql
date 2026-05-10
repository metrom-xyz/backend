ALTER TABLE transactions DROP COLUMN last_valid_block_height;
ALTER TABLE transactions ALTER COLUMN nonce SET NOT NULL;
