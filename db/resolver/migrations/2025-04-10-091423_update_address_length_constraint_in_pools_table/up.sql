ALTER TABLE amm_pools DROP CONSTRAINT address_length;
ALTER TABLE amm_pools
ADD CONSTRAINT id_length CHECK (LENGTH(id) <= 32);
---
ALTER TABLE amm_pool_tokens DROP CONSTRAINT pool_address_length;
ALTER TABLE amm_pool_tokens
ADD CONSTRAINT pool_id_length CHECK (LENGTH(pool_id) <= 32);