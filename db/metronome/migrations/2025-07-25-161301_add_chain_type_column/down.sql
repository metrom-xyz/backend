-- amm_pools
ALTER TABLE amm_pools DROP CONSTRAINT amm_pools_pkey;
ALTER TABLE amm_pools ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE amm_pools DROP COLUMN chain_type;

-- base_weighted_positions
ALTER TABLE base_weighted_positions DROP CONSTRAINT base_weighted_positions_pkey;
ALTER TABLE base_weighted_positions ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE base_weighted_positions DROP COLUMN chain_type;

-- campaigns
ALTER TABLE campaigns DROP CONSTRAINT campaigns_pkey;
ALTER TABLE campaigns ADD PRIMARY KEY (chain_id, id);
ALTER TABLE campaigns DROP COLUMN chain_type;

-- checkpoints
ALTER TABLE checkpoints DROP CONSTRAINT checkpoints_pkey;
ALTER TABLE checkpoints ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE checkpoints DROP COLUMN chain_type;

-- claims
ALTER TABLE claims DROP CONSTRAINT claims_pkey;
ALTER TABLE claims ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE claims DROP COLUMN chain_type;

-- concentrated_amm_pool_liquidity_positions
ALTER TABLE concentrated_amm_pool_liquidity_positions DROP CONSTRAINT concentrated_amm_pool_liquidity_positions_pkey;
ALTER TABLE concentrated_amm_pool_liquidity_positions ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE concentrated_amm_pool_liquidity_positions DROP COLUMN chain_type;

-- full_range_amm_pool_liquidity_positions
ALTER TABLE full_range_amm_pool_liquidity_positions DROP CONSTRAINT full_range_amm_pool_liquidity_positions_pkey;
ALTER TABLE full_range_amm_pool_liquidity_positions ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE full_range_amm_pool_liquidity_positions DROP COLUMN chain_type;

-- gmx_v1_targets
ALTER TABLE gmx_v1_targets DROP CONSTRAINT gmx_v1_targets_pkey;
ALTER TABLE gmx_v1_targets ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE gmx_v1_targets DROP COLUMN chain_type;

-- kpi_measurements
ALTER TABLE kpi_measurements DROP CONSTRAINT kpi_measurements_pkey;
ALTER TABLE kpi_measurements ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE kpi_measurements DROP COLUMN chain_type;

-- liquity_v2_debt_positions
ALTER TABLE liquity_v2_debt_positions DROP CONSTRAINT liquity_v2_debt_positions_pkey;
ALTER TABLE liquity_v2_debt_positions ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE liquity_v2_debt_positions DROP COLUMN chain_type;

-- liquity_v2_targets
ALTER TABLE liquity_v2_targets DROP CONSTRAINT liquity_v2_targets_pkey;
ALTER TABLE liquity_v2_targets ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE liquity_v2_targets DROP COLUMN chain_type;

-- merkle_trees
ALTER TABLE merkle_trees DROP CONSTRAINT merkle_trees_pkey;
ALTER TABLE merkle_trees ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE merkle_trees DROP COLUMN chain_type;

-- point_assignments
ALTER TABLE point_assignments DROP CONSTRAINT point_assignments_pkey;
ALTER TABLE point_assignments ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE point_assignments DROP COLUMN chain_type;

-- points
ALTER TABLE points DROP CONSTRAINT points_pkey;
ALTER TABLE points ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE points DROP COLUMN chain_type;

-- reward_assignments
ALTER TABLE reward_assignments DROP CONSTRAINT reward_assignments_pkey;
ALTER TABLE reward_assignments ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE reward_assignments DROP COLUMN chain_type;

-- rewards
ALTER TABLE rewards DROP CONSTRAINT rewards_pkey;
ALTER TABLE rewards ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE rewards DROP COLUMN chain_type;

-- specifications
ALTER TABLE specifications DROP CONSTRAINT specifications_pkey;
ALTER TABLE specifications ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE specifications DROP COLUMN chain_type;

-- tokenized_vault_positions
ALTER TABLE tokenized_vault_positions DROP CONSTRAINT tokenized_vault_positions_pkey;
ALTER TABLE tokenized_vault_positions ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE tokenized_vault_positions DROP COLUMN chain_type;

-- tvl_measurements
ALTER TABLE tvl_measurements DROP CONSTRAINT tvl_measurements_pkey;
ALTER TABLE tvl_measurements ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE tvl_measurements DROP COLUMN chain_type;
