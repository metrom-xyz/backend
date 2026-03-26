CREATE MATERIALIZED VIEW latest_api_datas AS
SELECT DISTINCT
    ON (ad.chain_type, ad.chain_id, ad.campaign_id) ad.chain_type,
    ad.chain_id,
    ad.campaign_id,
    ad.apr,
    ad.usd_tvl,
    ad.daily_usd_rewards,
    ad.daily_points_per_1k
FROM
    api_data ad
    JOIN campaigns c ON ad.chain_type = c.chain_type
    AND ad.chain_id = c.chain_id
    AND ad.campaign_id = c.id
WHERE
    c.valid = TRUE
    AND c."to" >= NOW ()
ORDER BY
    chain_type,
    chain_id,
    campaign_id,
    inserted_at DESC;

---
CREATE MATERIALIZED VIEW latest_usd_tvl_per_group AS
SELECT DISTINCT
    ON (t.chain_type, t.chain_id, t.group_key) t.chain_type,
    t.chain_id,
    t.group_key,
    ad.usd_tvl
FROM
    campaigns c
    JOIN campaign_targets t ON c.chain_type = t.chain_type
    AND c.chain_id = t.chain_id
    AND c.id = t.campaign_id
    JOIN api_data ad ON ad.chain_type = c.chain_type
    AND ad.chain_id = c.chain_id
    AND ad.campaign_id = c.id
ORDER BY
    t.chain_type,
    t.chain_id,
    t.group_key,
    ad.inserted_at DESC;