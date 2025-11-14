UPDATE campaign_targets
SET body = jsonb_set(
        body,
        '{blacklisted_cross_borrow_collaterals}',
        '[]'::jsonb,
        true
    )
WHERE body->>'type' = 'aave-v3-net-supply';