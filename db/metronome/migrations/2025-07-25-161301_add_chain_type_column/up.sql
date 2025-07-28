-- amm_pools
ALTER TABLE amm_pools ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE amm_pools ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE amm_pools ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE amm_pools DROP CONSTRAINT amm_pools_pkey;
ALTER TABLE amm_pools ADD PRIMARY KEY (chain_type, chain_id, campaign_id, id);

-- base_weighted_positions
ALTER TABLE base_weighted_positions ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE base_weighted_positions ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE base_weighted_positions ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE base_weighted_positions DROP CONSTRAINT base_weighted_positions_pkey;
ALTER TABLE base_weighted_positions ADD PRIMARY KEY (chain_type, chain_id, campaign_id, id);

-- checkpoints
ALTER TABLE checkpoints ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE checkpoints ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE checkpoints ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE checkpoints DROP CONSTRAINT checkpoints_pkey;
ALTER TABLE checkpoints ADD PRIMARY KEY (chain_type, chain_id, id);

-- claims
ALTER TABLE claims ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE claims ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE claims ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE claims DROP CONSTRAINT claims_pkey;
ALTER TABLE claims ADD PRIMARY KEY (chain_type, chain_id, campaign_id, token_address, account);

-- concentrated_amm_pool_liquidity_positions
ALTER TABLE concentrated_amm_pool_liquidity_positions ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE concentrated_amm_pool_liquidity_positions ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE concentrated_amm_pool_liquidity_positions ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE concentrated_amm_pool_liquidity_positions DROP CONSTRAINT positions_pkey;
ALTER TABLE concentrated_amm_pool_liquidity_positions ADD PRIMARY KEY (chain_type, chain_id, campaign_id, id);

-- full_range_amm_pool_liquidity_positions
ALTER TABLE full_range_amm_pool_liquidity_positions ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE full_range_amm_pool_liquidity_positions ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE full_range_amm_pool_liquidity_positions ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE full_range_amm_pool_liquidity_positions DROP CONSTRAINT full_range_amm_pool_liquidity_positions_pkey;
ALTER TABLE full_range_amm_pool_liquidity_positions ADD PRIMARY KEY (chain_type, chain_id, campaign_id, owner);

-- gmx_v1_targets
ALTER TABLE gmx_v1_targets ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE gmx_v1_targets ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE gmx_v1_targets ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE gmx_v1_targets DROP CONSTRAINT gmx_v1_targets_pkey;
ALTER TABLE gmx_v1_targets ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- kpi_measurements
ALTER TABLE kpi_measurements ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE kpi_measurements ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE kpi_measurements ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE kpi_measurements DROP CONSTRAINT kpi_measurements_pkey;
ALTER TABLE kpi_measurements ADD PRIMARY KEY (chain_type, chain_id, campaign_id, "from", "to");

-- liquity_v2_debt_positions
ALTER TABLE liquity_v2_debt_positions ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE liquity_v2_debt_positions ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE liquity_v2_debt_positions ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE liquity_v2_debt_positions DROP CONSTRAINT liquity_v2_debt_positions_pkey;
ALTER TABLE liquity_v2_debt_positions ADD PRIMARY KEY (chain_type, chain_id, campaign_id, id);

-- liquity_v2_targets
ALTER TABLE liquity_v2_targets ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE liquity_v2_targets ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE liquity_v2_targets ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE liquity_v2_targets DROP CONSTRAINT liquity_v2_targets_pkey;
ALTER TABLE liquity_v2_targets ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- merkle_trees
ALTER TABLE merkle_trees ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE merkle_trees ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE merkle_trees ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE merkle_trees DROP CONSTRAINT merkle_trees_pkey;
ALTER TABLE merkle_trees ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- point_assignments
ALTER TABLE point_assignments ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE point_assignments ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE point_assignments ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE point_assignments DROP CONSTRAINT point_assignments_pkey;
ALTER TABLE point_assignments ADD PRIMARY KEY (chain_type, chain_id, campaign_id, account);

-- points
ALTER TABLE points ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE points ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE points ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE points DROP CONSTRAINT points_pkey;
ALTER TABLE points ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- reward_assignments
ALTER TABLE reward_assignments ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE reward_assignments ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE reward_assignments ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE reward_assignments DROP CONSTRAINT reward_assignments_pkey;
ALTER TABLE reward_assignments ADD PRIMARY KEY (chain_type, chain_id, campaign_id, token_address, account);

-- rewards
ALTER TABLE rewards ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE rewards ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE rewards ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE rewards DROP CONSTRAINT rewards_pkey;
ALTER TABLE rewards ADD PRIMARY KEY (chain_type, chain_id, campaign_id, token_address);

-- specifications
ALTER TABLE specifications ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE specifications ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE specifications ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE specifications DROP CONSTRAINT specifications_pkey;
ALTER TABLE specifications ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

-- tokenized_vault_positions
ALTER TABLE tokenized_vault_positions ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE tokenized_vault_positions ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE tokenized_vault_positions ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE tokenized_vault_positions DROP CONSTRAINT alm_strategy_positions_pkey;
ALTER TABLE tokenized_vault_positions ADD PRIMARY KEY (chain_type, chain_id, campaign_id, owner);

-- tvl_measurements
ALTER TABLE tvl_measurements ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE tvl_measurements ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE tvl_measurements ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE tvl_measurements DROP CONSTRAINT tvl_measurements_pkey;
ALTER TABLE tvl_measurements ADD PRIMARY KEY (chain_type, chain_id, pool_id, measured_at);

-- drop the campaigns-related foreign keys
ALTER TABLE amm_pools DROP CONSTRAINT fk_campaign;
ALTER TABLE base_weighted_positions DROP CONSTRAINT fk_campaign;
ALTER TABLE claims DROP CONSTRAINT fk_campaign;
ALTER TABLE concentrated_amm_pool_liquidity_positions DROP CONSTRAINT fk_campaign;
ALTER TABLE full_range_amm_pool_liquidity_positions DROP CONSTRAINT fk_campaign;
ALTER TABLE gmx_v1_targets DROP CONSTRAINT fk_campaign;
ALTER TABLE kpi_measurements DROP CONSTRAINT fk_campaign;
ALTER TABLE liquity_v2_debt_positions DROP CONSTRAINT fk_campaign;
ALTER TABLE liquity_v2_targets DROP CONSTRAINT fk_campaign;
ALTER TABLE merkle_trees DROP CONSTRAINT fk_campaign;
ALTER TABLE point_assignments DROP CONSTRAINT fk_campaign;
ALTER TABLE points DROP CONSTRAINT fk_campaign;
ALTER TABLE reward_assignments DROP CONSTRAINT fk_campaign;
ALTER TABLE rewards DROP CONSTRAINT fk_campaign;
ALTER TABLE specifications DROP CONSTRAINT fk_campaign;
ALTER TABLE tokenized_vault_positions DROP CONSTRAINT fk_campaign;

-- campaigns (MUST BE AT THE END)
ALTER TABLE campaigns ADD COLUMN chain_type VARCHAR(32) DEFAULT 'evm';
ALTER TABLE campaigns ALTER COLUMN chain_type SET NOT NULL;
ALTER TABLE campaigns ALTER COLUMN chain_type DROP DEFAULT;
ALTER TABLE campaigns DROP CONSTRAINT campaigns_pkey;
ALTER TABLE campaigns ADD PRIMARY KEY (chain_type, chain_id, id);

-- recreate the campaigns-related foreign keys
ALTER TABLE amm_pools ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE base_weighted_positions ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE claims ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE concentrated_amm_pool_liquidity_positions ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE full_range_amm_pool_liquidity_positions ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE gmx_v1_targets ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE kpi_measurements ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE liquity_v2_debt_positions ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE liquity_v2_targets ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE merkle_trees ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE point_assignments ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE points ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE reward_assignments ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE rewards ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE specifications ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
ALTER TABLE tokenized_vault_positions ADD CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns (chain_type, chain_id, id);
