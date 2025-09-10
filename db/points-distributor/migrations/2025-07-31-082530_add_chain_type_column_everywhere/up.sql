-- drop the related foreign keys
ALTER TABLE amm_pool_liquidity_targets DROP CONSTRAINT fk_campaign;
ALTER TABLE amm_pool_net_swap_volume_targets DROP CONSTRAINT fk_campaign;
ALTER TABLE base_positions DROP CONSTRAINT fk_campaign;
ALTER TABLE concentrated_liquidity_amm_pool_positions DROP CONSTRAINT fk_campaign;
ALTER TABLE concentrated_liquidity_amm_pools DROP CONSTRAINT fk_campaign;
ALTER TABLE distribution_snapshots DROP CONSTRAINT fk_campaign;
ALTER TABLE distributions DROP CONSTRAINT fk_campaign;
ALTER TABLE full_range_liquidity_amm_pool_positions DROP CONSTRAINT fk_campaign;
ALTER TABLE full_range_liquidity_amm_pool_tokens DROP CONSTRAINT fk_campaign;
ALTER TABLE full_range_liquidity_amm_pools DROP CONSTRAINT fk_campaign;
ALTER TABLE gmx_v1_liquidity_targets DROP CONSTRAINT fk_campaign;
ALTER TABLE liquity_v2_debt_targets DROP CONSTRAINT fk_campaign;
ALTER TABLE liquity_v2_stability_pool_targets DROP CONSTRAINT fk_campaign;
ALTER TABLE tokenized_vault_positions DROP CONSTRAINT fk_campaign;

-- amm_pool_liquidity_targets
ALTER TABLE amm_pool_liquidity_targets ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE amm_pool_liquidity_targets ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE amm_pool_liquidity_targets ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE amm_pool_liquidity_targets DROP CONSTRAINT amm_pool_liquidity_targets_pkey;
ALTER TABLE amm_pool_liquidity_targets ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- amm_pool_net_swap_volume_targets
ALTER TABLE amm_pool_net_swap_volume_targets ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE amm_pool_net_swap_volume_targets ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE amm_pool_net_swap_volume_targets ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE amm_pool_net_swap_volume_targets DROP CONSTRAINT amm_pool_net_swap_volume_targets_pkey;
ALTER TABLE amm_pool_net_swap_volume_targets ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- base_positions
ALTER TABLE base_positions ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE base_positions ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE base_positions ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE base_positions DROP CONSTRAINT base_positions_pkey;
ALTER TABLE base_positions ADD PRIMARY KEY (chain_type, chain_id, campaign_id, id);

-- concentrated_liquidity_amm_pool_positions
ALTER TABLE concentrated_liquidity_amm_pool_positions ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE concentrated_liquidity_amm_pool_positions ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE concentrated_liquidity_amm_pool_positions ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE concentrated_liquidity_amm_pool_positions DROP CONSTRAINT concentrated_liquidity_amm_pool_positions_pkey;
ALTER TABLE concentrated_liquidity_amm_pool_positions ADD PRIMARY KEY (chain_type, chain_id, campaign_id, id);

-- concentrated_liquidity_amm_pools
ALTER TABLE concentrated_liquidity_amm_pools ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE concentrated_liquidity_amm_pools ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE concentrated_liquidity_amm_pools ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE concentrated_liquidity_amm_pools DROP CONSTRAINT concentrated_liquidity_amm_pools_pkey;
ALTER TABLE concentrated_liquidity_amm_pools ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- distribution_snapshots
ALTER TABLE distribution_snapshots ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE distribution_snapshots ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE distribution_snapshots ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE distribution_snapshots DROP CONSTRAINT distribution_snapshots_pkey;
ALTER TABLE distribution_snapshots ADD PRIMARY KEY (chain_type, chain_id, campaign_id, timestamp);

-- distributions
ALTER TABLE distributions ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE distributions ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE distributions ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE distributions DROP CONSTRAINT distributions_pkey;
ALTER TABLE distributions ADD PRIMARY KEY (chain_type, chain_id, campaign_id, account);

-- full_range_liquidity_amm_pool_positions
ALTER TABLE full_range_liquidity_amm_pool_positions ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE full_range_liquidity_amm_pool_positions ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE full_range_liquidity_amm_pool_positions ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE full_range_liquidity_amm_pool_positions DROP CONSTRAINT full_range_liquidity_amm_pool_positions_pkey;
ALTER TABLE full_range_liquidity_amm_pool_positions ADD PRIMARY KEY (chain_type, chain_id, campaign_id, id);

-- full_range_liquidity_amm_pool_tokens
ALTER TABLE full_range_liquidity_amm_pool_tokens ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE full_range_liquidity_amm_pool_tokens ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE full_range_liquidity_amm_pool_tokens ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE full_range_liquidity_amm_pool_tokens DROP CONSTRAINT full_range_liquidity_amm_pool_tokens_pkey;
ALTER TABLE full_range_liquidity_amm_pool_tokens ADD PRIMARY KEY (chain_type, chain_id, campaign_id, address);

-- full_range_liquidity_amm_pools
ALTER TABLE full_range_liquidity_amm_pools ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE full_range_liquidity_amm_pools ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE full_range_liquidity_amm_pools ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE full_range_liquidity_amm_pools DROP CONSTRAINT full_range_liquidity_amm_pools_pkey;
ALTER TABLE full_range_liquidity_amm_pools ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- gmx_v1_liquidity_targets
ALTER TABLE gmx_v1_liquidity_targets ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE gmx_v1_liquidity_targets ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE gmx_v1_liquidity_targets ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE gmx_v1_liquidity_targets DROP CONSTRAINT gmx_v1_liquidity_targets_pkey;
ALTER TABLE gmx_v1_liquidity_targets ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- liquity_v2_debt_targets
ALTER TABLE liquity_v2_debt_targets ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE liquity_v2_debt_targets ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE liquity_v2_debt_targets ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE liquity_v2_debt_targets DROP CONSTRAINT debt_targets_pkey;
ALTER TABLE liquity_v2_debt_targets ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- liquity_v2_stability_pool_targets
ALTER TABLE liquity_v2_stability_pool_targets ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE liquity_v2_stability_pool_targets ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE liquity_v2_stability_pool_targets ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE liquity_v2_stability_pool_targets DROP CONSTRAINT stability_pool_targets_pkey;
ALTER TABLE liquity_v2_stability_pool_targets ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- tokenized_vault_positions
ALTER TABLE tokenized_vault_positions ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE tokenized_vault_positions ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE tokenized_vault_positions ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE tokenized_vault_positions DROP CONSTRAINT alm_strategy_positions_pkey;
ALTER TABLE tokenized_vault_positions ADD PRIMARY KEY (chain_type, chain_id, campaign_id, owner);

-- campaigns
ALTER TABLE campaigns ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE campaigns ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE campaigns ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE campaigns DROP CONSTRAINT campaigns_pkey;
ALTER TABLE campaigns ADD PRIMARY KEY (chain_type, chain_id, id);

-- recreate the related foreign keys
ALTER TABLE amm_pool_liquidity_targets ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE amm_pool_net_swap_volume_targets ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE base_positions ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE concentrated_liquidity_amm_pool_positions ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE concentrated_liquidity_amm_pools ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE distribution_snapshots ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE distributions ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE full_range_liquidity_amm_pool_positions ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE full_range_liquidity_amm_pool_tokens ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE full_range_liquidity_amm_pools ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE gmx_v1_liquidity_targets ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE liquity_v2_debt_targets ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE liquity_v2_stability_pool_targets ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
ALTER TABLE tokenized_vault_positions ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id);
