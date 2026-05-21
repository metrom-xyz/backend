-- Drop matviews (their unique indexes are dropped by cascade).
DROP MATERIALIZED VIEW IF EXISTS latest_usd_tvl_per_group;

---
DROP MATERIALIZED VIEW IF EXISTS latest_api_datas;

---
-- These covered (chain_type, chain_id, campaign_id[, asset], inserted_at DESC).
-- After collapse the natural primary key serves the same lookups.
DROP INDEX IF EXISTS idx_api_data_latest;

---
DROP INDEX IF EXISTS idx_distributable_usd_prices_latest;

---
-- Collapse api_data to one row per (chain_type, chain_id, campaign_id).
DELETE FROM api_data ad
USING (
    SELECT chain_type, chain_id, campaign_id, MAX(inserted_at) AS keep
    FROM api_data
    GROUP BY chain_type, chain_id, campaign_id
) latest
WHERE ad.chain_type = latest.chain_type
    AND ad.chain_id = latest.chain_id
    AND ad.campaign_id = latest.campaign_id
    AND ad.inserted_at < latest.keep;

---
ALTER TABLE api_data DROP CONSTRAINT api_data_pkey;

---
ALTER TABLE api_data DROP COLUMN inserted_at;

---
ALTER TABLE api_data ADD PRIMARY KEY (chain_type, chain_id, campaign_id);

---
-- Collapse distributable_usd_prices to one row per (chain_type, chain_id, campaign_id, asset).
DELETE FROM distributable_usd_prices dup
USING (
    SELECT chain_type, chain_id, campaign_id, asset, MAX(inserted_at) AS keep
    FROM distributable_usd_prices
    GROUP BY chain_type, chain_id, campaign_id, asset
) latest
WHERE dup.chain_type = latest.chain_type
    AND dup.chain_id = latest.chain_id
    AND dup.campaign_id = latest.campaign_id
    AND dup.asset = latest.asset
    AND dup.inserted_at < latest.keep;

---
ALTER TABLE distributable_usd_prices DROP CONSTRAINT distributable_usd_prices_pkey;

---
ALTER TABLE distributable_usd_prices DROP COLUMN inserted_at;

---
ALTER TABLE distributable_usd_prices
    ADD PRIMARY KEY (chain_type, chain_id, campaign_id, asset);
