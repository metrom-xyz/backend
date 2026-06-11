-- Drop fixed address-length CHECK constraints so non-EVM addresses (Solana/
-- Aptos 32-byte, and Sui tagged coin types up to 96 bytes) can be stored.

ALTER TABLE IF EXISTS tokens DROP CONSTRAINT IF EXISTS address_length;

ALTER TABLE IF EXISTS pools DROP CONSTRAINT IF EXISTS address_length;
ALTER TABLE IF EXISTS pools DROP CONSTRAINT IF EXISTS id_length;
ALTER TABLE IF EXISTS pools DROP CONSTRAINT IF EXISTS pool_id_length;

ALTER TABLE IF EXISTS pool_tokens DROP CONSTRAINT IF EXISTS pool_address_length;
ALTER TABLE IF EXISTS pool_tokens DROP CONSTRAINT IF EXISTS token_address_length;

ALTER TABLE IF EXISTS amm_pools DROP CONSTRAINT IF EXISTS id_length;
ALTER TABLE IF EXISTS amm_pool_tokens DROP CONSTRAINT IF EXISTS pool_id_length;
