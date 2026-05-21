CREATE UNIQUE INDEX idx_latest_api_datas_pk
    ON latest_api_datas (chain_type, chain_id, campaign_id);

---
CREATE UNIQUE INDEX idx_latest_usd_tvl_per_group_pk
    ON latest_usd_tvl_per_group (chain_type, chain_id, group_key);
