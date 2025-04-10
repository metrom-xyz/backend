ALTER TABLE amm_pools DROP CONSTRAINT address_length;
ALTER TABLE amm_pools
ADD CONSTRAINT id_length CHECK (LENGTH(id) <= 32);
---
ALTER TABLE tvl_measurements DROP CONSTRAINT pool_address_length;
ALTER TABLE tvl_measurements
ADD CONSTRAINT pool_id_length CHECK (LENGTH(pool_id) <= 32);