ALTER TABLE amm_pool_net_swap_volume_targets DROP COLUMN amm;
ALTER TABLE amm_pool_net_swap_volume_targets DROP COLUMN dex;
ALTER TABLE amm_pool_net_swap_volume_targets
ADD COLUMN pool_id BYTEA NOT NULL DEFAULT '\x0000000000000000000000000000000000000000';
ALTER TABLE amm_pool_net_swap_volume_targets
ALTER COLUMN pool_id DROP DEFAULT;