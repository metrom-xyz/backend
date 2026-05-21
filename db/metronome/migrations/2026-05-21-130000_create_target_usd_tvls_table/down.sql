ALTER TABLE api_data ADD COLUMN usd_tvl DOUBLE PRECISION;

---
UPDATE api_data ad
SET usd_tvl = tut.usd_tvl
FROM campaign_targets t
    JOIN target_usd_tvls tut ON tut.chain_type = t.chain_type
        AND tut.chain_id = t.chain_id
        AND tut.group_key = t.group_key
WHERE ad.chain_type = t.chain_type
    AND ad.chain_id = t.chain_id
    AND ad.campaign_id = t.campaign_id;

---
ALTER TABLE api_data ALTER COLUMN usd_tvl SET NOT NULL;

---
DROP TABLE target_usd_tvls;
