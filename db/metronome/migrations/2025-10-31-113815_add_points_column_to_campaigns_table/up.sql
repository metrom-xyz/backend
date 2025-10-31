ALTER TABLE campaigns
ADD COLUMN points BOOLEAN NOT NULL DEFAULT FALSE;
---
WITH points AS (
    SELECT d.chain_type,
        d.chain_id,
        d.campaign_id,
        COUNT(*) AS rows_amount,
        COUNT(d.asset) AS amount_non_null_assets,
        BOOL_AND(d.asset IS NULL) AS all_assets_null
    FROM distributables d
    GROUP BY d.chain_type,
        d.chain_id,
        d.campaign_id
)
UPDATE campaigns c
SET points = TRUE
FROM points p
WHERE c.chain_type = p.chain_type
    AND c.chain_id = p.chain_id
    AND c.id = p.campaign_id
    AND p.rows_amount = 1
    AND p.amount_non_null_assets = 0
    AND p.all_assets_null = TRUE;
---
ALTER TABLE campaigns
ALTER COLUMN points DROP DEFAULT;