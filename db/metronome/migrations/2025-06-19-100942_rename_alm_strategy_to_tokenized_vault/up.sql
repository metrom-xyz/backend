ALTER TABLE concentrated_amm_pool_liquidity_positions
    RENAME COLUMN alm_strategy_id TO tokenized_vault_id;
ALTER TABLE base_weighted_positions
ADD COLUMN tokenized_vault_id BYTEA;
ALTER TABLE alm_strategy_positions
    RENAME TO tokenized_vault_positions;
ALTER TABLE tokenized_vault_positions
    RENAME COLUMN liquidity TO shares;
ALTER TABLE tokenized_vault_positions
    RENAME COLUMN strategy_id TO vault_id;