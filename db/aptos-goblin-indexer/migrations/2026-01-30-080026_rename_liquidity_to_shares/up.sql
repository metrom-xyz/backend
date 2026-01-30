ALTER TABLE positions
    RENAME COLUMN liquidity TO shares;
ALTER TABLE position_versions
    RENAME COLUMN liquidity TO shares;