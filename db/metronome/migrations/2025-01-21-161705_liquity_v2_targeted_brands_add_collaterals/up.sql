ALTER TABLE liquity_v2_debt_targeted_brands
ADD collaterals BYTEA [] DEFAULT ARRAY []::BYTEA [];
ALTER TABLE liquity_v2_debt_targeted_brands ALTER collaterals
SET NOT NULL;