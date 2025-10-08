ALTER TABLE aave_v3_measurements
ADD COLUMN net_supply DOUBLE PRECISION DEFAULT 0;
UPDATE aave_v3_measurements
SET net_supply = 0
WHERE net_supply IS NULL;
ALTER TABLE aave_v3_measurements
ALTER COLUMN net_supply
SET NOT NULL;