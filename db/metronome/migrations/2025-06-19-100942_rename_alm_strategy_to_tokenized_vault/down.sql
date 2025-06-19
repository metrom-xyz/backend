ALTER TABLE alm_strategy_positions
    RENAME COLUMN shares TO liquidity;
ALTER TABLE alm_strategy_positions
    RENAME COLUMN vault_id TO strategy_id;
ALTER TABLE tokenized_vault_positions
    RENAME TO alm_strategy_positions;
ALTER TABLE base_weighted_positions DROP COLUMN tokenized_vault_id;
ALTER TABLE concentrated_amm_pool_liquidity_positions
    RENAME COLUMN tokenized_vault_id TO alm_strategy_id;