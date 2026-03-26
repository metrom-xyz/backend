CREATE INDEX idx_api_data_latest ON api_data (
    chain_type,
    chain_id,
    campaign_id,
    inserted_at DESC
) INCLUDE (apr, daily_usd_rewards, usd_tvl);

---
CREATE INDEX idx_campaign_targets_group ON campaign_targets (group_key, chain_type, chain_id, campaign_id);

---
CREATE INDEX idx_distributable_usd_prices_latest ON distributable_usd_prices (
    chain_type,
    chain_id,
    campaign_id,
    asset,
    inserted_at DESC
) INCLUDE (usd_price);

---
CREATE INDEX idx_distributables_campaign ON distributables (chain_type, chain_id, campaign_id, asset) INCLUDE (amount, remaining);