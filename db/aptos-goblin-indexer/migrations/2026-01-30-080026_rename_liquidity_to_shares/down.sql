ALTER TABLE positions
    RENAME COLUMN shares TO liquidity;
ALTER TABLE position_versions
    RENAME COLUMN shares TO liquidity;