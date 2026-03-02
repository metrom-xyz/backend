ALTER TABLE campaign_targets
ADD COLUMN group_key JSONB;
---
UPDATE campaign_targets
SET group_key = CASE
        body->>'type' -- AmmPoolLiquidity
        WHEN 'amm-pool-liquidity' THEN jsonb_build_object(
            'type',
            body->>'type',
            'amm',
            body->'amm',
            'dex',
            body->'dex',
            'pool',
            body->'pool'
        ) -- JumperWhitelistedAmmPoolLiquidity
        WHEN 'jumper-whitelisted-amm-pool-liquidity' THEN jsonb_build_object(
            'type',
            body->>'type',
            'amm',
            body->'amm',
            'dex',
            body->'dex',
            'pool',
            body->'pool'
        ) -- AaveV3BridgeAndSupply
        WHEN 'aave-v3-bridge-and-supply' THEN jsonb_build_object(
            'type',
            body->>'type',
            'bridge_brand',
            body->'bridge_brand',
            'aave_v3_brand',
            body->'aave_v3_brand',
            'aave_v3_market',
            body->'aave_v3_market',
            'aave_v3_collateral',
            body->'aave_v3_collateral'
        ) -- All other variants → full body
        ELSE body
    END;
---
ALTER TABLE campaign_targets
ALTER COLUMN group_key
SET NOT NULL;