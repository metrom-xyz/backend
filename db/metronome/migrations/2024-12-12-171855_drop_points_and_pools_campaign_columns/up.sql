ALTER TABLE campaigns DROP CONSTRAINT pool_address_length,
    DROP COLUMN pool_address,
    DROP COLUMN dex,
    DROP COLUMN amm,
    DROP COLUMN tick,
    DROP CONSTRAINT positive_points,
    DROP COLUMN points;