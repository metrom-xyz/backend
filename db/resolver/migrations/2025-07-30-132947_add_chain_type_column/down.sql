-- tokens
ALTER TABLE tokens DROP CONSTRAINT tokens_pkey;
ALTER TABLE tokens ADD PRIMARY KEY (chain_id, address);
ALTER TABLE tokens DROP COLUMN chain_type;

-- amm_pools
ALTER TABLE amm_pools DROP CONSTRAINT amm_pools_pkey;
ALTER TABLE amm_pools ADD PRIMARY KEY (chain_id, id);
ALTER TABLE amm_pools DROP COLUMN chain_type;

-- amm_pool_tokens
ALTER TABLE amm_pool_tokens DROP CONSTRAINT amm_pool_tokens_pkey;
ALTER TABLE amm_pool_tokens ADD PRIMARY KEY (chain_id, pool_id, token_address);
ALTER TABLE amm_pool_tokens DROP COLUMN chain_type;
