ALTER TABLE tokens DROP CONSTRAINT address_length;
ALTER TABLE amm_pools DROP CONSTRAINT id_length;
ALTER TABLE amm_pool_tokens DROP CONSTRAINT pool_id_length;
ALTER TABLE amm_pool_tokens DROP CONSTRAINT token_address_length;
