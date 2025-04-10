ALTER TABLE amm_pools DROP CONSTRAINT id_length;
ALTER TABLE amm_pools
ADD CONSTRAINT address_length CHECK (LENGTH(id) = 20);
---
ALTER TABLE tvl_measurements DROP CONSTRAINT pool_id_length;
ALTER TABLE tvl_measurements
ADD CONSTRAINT pool_address_length CHECK (LENGTH(pool_id) = 20);