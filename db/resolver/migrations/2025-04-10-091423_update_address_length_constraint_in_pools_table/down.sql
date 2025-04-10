ALTER TABLE amm_pools DROP CONSTRAINT id_length;
ALTER TABLE amm_pools
ADD CONSTRAINT address_length CHECK (LENGTH(id) = 20);
---
ALTER TABLE amm_pool_tokens DROP CONSTRAINT pool_id_length;
ALTER TABLE amm_pool_tokens
ADD CONSTRAINT pool_address_length CHECK (LENGTH(pool_id) = 20);