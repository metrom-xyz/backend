ALTER TABLE aave_v3_bridge_and_supply_targets
ADD COLUMN boosting_factor NUMERIC NOT NULL DEFAULT '1000000';