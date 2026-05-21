-- Per-target (group_key) USD TVL — same value for every campaign in a group,
-- so storing it once per (chain_type, chain_id, group_key) replaces the
-- per-campaign duplication previously kept on api_data.usd_tvl.
CREATE TABLE target_usd_tvls (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    group_key JSONB NOT NULL,
    usd_tvl DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (chain_type, chain_id, group_key)
);

---
-- Backfill from the existing per-campaign data. Multiple campaigns in the
-- same group should already share a usd_tvl, so MAX is a safe representative.
INSERT INTO target_usd_tvls (chain_type, chain_id, group_key, usd_tvl)
SELECT
    t.chain_type,
    t.chain_id,
    t.group_key,
    MAX(ad.usd_tvl) AS usd_tvl
FROM campaign_targets t
    JOIN api_data ad ON ad.chain_type = t.chain_type
        AND ad.chain_id = t.chain_id
        AND ad.campaign_id = t.campaign_id
GROUP BY t.chain_type, t.chain_id, t.group_key;

---
ALTER TABLE api_data DROP COLUMN usd_tvl;
