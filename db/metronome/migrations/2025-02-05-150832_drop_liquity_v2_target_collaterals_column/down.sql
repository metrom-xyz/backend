ALTER TABLE liquity_v2_targets
ADD collaterals BYTEA [] DEFAULT ARRAY []::BYTEA [];
ALTER TABLE liquity_v2_targets ALTER collaterals
SET NOT NULL;