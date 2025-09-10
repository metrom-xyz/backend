-- amm_pool_liquidity_targets
ALTER TABLE amm_pool_liquidity_targets DROP CONSTRAINT amm_pool_liquidity_targets_pkey;
ALTER TABLE amm_pool_liquidity_targets ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE amm_pool_liquidity_targets DROP COLUMN chain_type;

-- amm_pool_net_swap_volume_targets
ALTER TABLE amm_pool_net_swap_volume_targets DROP CONSTRAINT amm_pool_net_swap_volume_targets_pkey;
ALTER TABLE amm_pool_net_swap_volume_targets ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE amm_pool_net_swap_volume_targets DROP COLUMN chain_type;

-- base_positions
ALTER TABLE base_positions DROP CONSTRAINT base_positions_pkey;
ALTER TABLE base_positions ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE base_positions DROP COLUMN chain_type;

-- concentrated_liquidity_amm_pool_positions
ALTER TABLE concentrated_liquidity_amm_pool_positions DROP CONSTRAINT concentrated_liquidity_amm_pool_positions_pkey;
ALTER TABLE concentrated_liquidity_amm_pool_positions ADD PRIMARY KEY (chain_id, campaign_id, id);
ALTER TABLE concentrated_liquidity_amm_pool_positions DROP COLUMN chain_type;

-- concentrated_liquidity_amm_pools
ALTER TABLE concentrated_liquidity_amm_pools DROP CONSTRAINT concentrated_liquidity_amm_pools_pkey;
ALTER TABLE concentrated_liquidity_amm_pools ADD PRIMARY KEY (chain_id, campaign_id, id);
ALTER TABLE concentrated_liquidity_amm_pools DROP COLUMN chain_type;

-- distribution_snapshots
ALTER TABLE distribution_snapshots DROP CONSTRAINT distribution_snapshots_pkey;
ALTER TABLE distribution_snapshots ADD PRIMARY KEY (chain_id, campaign_id, timestamp);
ALTER TABLE distribution_snapshots DROP COLUMN chain_type;

-- distributions
ALTER TABLE distributions DROP CONSTRAINT distributions_pkey;
ALTER TABLE distributions ADD PRIMARY KEY (chain_id, campaign_id, account);
ALTER TABLE distributions DROP COLUMN chain_type;

-- full_range_liquidity_amm_pool_positions
ALTER TABLE full_range_liquidity_amm_pool_positions DROP CONSTRAINT full_range_liquidity_amm_pool_positions_pkey;
ALTER TABLE full_range_liquidity_amm_pool_positions ADD PRIMARY KEY (chain_id, campaign_id, id);
ALTER TABLE full_range_liquidity_amm_pool_positions DROP COLUMN chain_type;

-- full_range_liquidity_amm_pool_tokens
ALTER TABLE full_range_liquidity_amm_pool_tokens DROP CONSTRAINT full_range_liquidity_amm_pool_tokens_pkey;
ALTER TABLE full_range_liquidity_amm_pool_tokens ADD PRIMARY KEY (chain_id, campaign_id, address);
ALTER TABLE full_range_liquidity_amm_pool_tokens DROP COLUMN chain_type;

-- full_range_liquidity_amm_pools
ALTER TABLE full_range_liquidity_amm_pools DROP CONSTRAINT full_range_liquidity_amm_pools_pkey;
ALTER TABLE full_range_liquidity_amm_pools ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE full_range_liquidity_amm_pools DROP COLUMN chain_type;

-- gmx_v1_liquidity_targets
ALTER TABLE gmx_v1_liquidity_targets DROP CONSTRAINT gmx_v1_liquidity_targets_pkey;
ALTER TABLE gmx_v1_liquidity_targets ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE gmx_v1_liquidity_targets DROP COLUMN chain_type;

-- liquity_v2_debt_targets
ALTER TABLE liquity_v2_debt_targets DROP CONSTRAINT liquity_v2_debt_targets_pkey;
ALTER TABLE liquity_v2_debt_targets ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE liquity_v2_debt_targets DROP COLUMN chain_type;

-- liquity_v2_stability_pool_targets
ALTER TABLE liquity_v2_stability_pool_targets DROP CONSTRAINT liquity_v2_stability_pool_targets_pkey;
ALTER TABLE liquity_v2_stability_pool_targets ADD PRIMARY KEY (chain_id, campaign_id);
ALTER TABLE liquity_v2_stability_pool_targets DROP COLUMN chain_type;

-- tokenized_vault_positions
ALTER TABLE tokenized_vault_positions DROP CONSTRAINT tokenized_vault_positions_pkey;
ALTER TABLE tokenized_vault_positions ADD PRIMARY KEY (chain_id, campaign_id, owner);
ALTER TABLE tokenized_vault_positions DROP COLUMN chain_type;