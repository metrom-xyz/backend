UPDATE campaign_targets
SET body = body - 'blacklisted_cross_borrow_collaterals'
WHERE body->>'type' = 'aave-v3-net-supply';