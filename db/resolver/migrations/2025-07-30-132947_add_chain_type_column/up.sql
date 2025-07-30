-- drop the related foreign keys
ALTER TABLE amm_pool_tokens DROP CONSTRAINT fk_pool;
ALTER TABLE amm_pool_tokens DROP CONSTRAINT fk_token;

-- tokens
ALTER TABLE tokens ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE tokens ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE tokens ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE tokens DROP CONSTRAINT tokens_pkey;
ALTER TABLE tokens ADD PRIMARY KEY (chain_type, chain_id, address);

-- amm_pools
ALTER TABLE amm_pools ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE amm_pools ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE amm_pools ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE amm_pools DROP CONSTRAINT pools_pkey;
ALTER TABLE amm_pools ADD PRIMARY KEY (chain_type, chain_id, id);

-- amm_pool_tokens
ALTER TABLE amm_pool_tokens ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE amm_pool_tokens ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE amm_pool_tokens ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE amm_pool_tokens DROP CONSTRAINT pool_tokens_pkey;
ALTER TABLE amm_pool_tokens ADD PRIMARY KEY (chain_type, chain_id, pool_id, token_address);

-- recreate the related foreign keys
ALTER TABLE amm_pool_tokens ADD CONSTRAINT fk_pool FOREIGN KEY (chain_type, chain_id, token_address) REFERENCES tokens(chain_type, chain_id, address);
ALTER TABLE amm_pool_tokens ADD CONSTRAINT fk_token FOREIGN KEY (chain_type, chain_id, pool_id) REFERENCES amm_pools(chain_type, chain_id, id);