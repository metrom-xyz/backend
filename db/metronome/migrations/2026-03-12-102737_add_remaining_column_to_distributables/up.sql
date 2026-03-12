ALTER TABLE distributables
ADD COLUMN remaining NUMERIC NOT NULL DEFAULT(0);
---
UPDATE distributables d
SET remaining = d.amount - COALESCE(a.assigned_amount, c.claimed_amount, 0)
FROM (
        SELECT chain_type,
            chain_id,
            campaign_id,
            asset,
            SUM(amount) AS assigned_amount
        FROM assignments
        GROUP BY chain_type,
            chain_id,
            campaign_id,
            asset
    ) a
    FULL JOIN (
        SELECT chain_type,
            chain_id,
            campaign_id,
            asset,
            SUM(amount) AS claimed_amount
        FROM claims
        GROUP BY chain_type,
            chain_id,
            campaign_id,
            asset
    ) c ON a.chain_type = c.chain_type
    AND a.chain_id = c.chain_id
    AND a.campaign_id = c.campaign_id
    AND a.asset = c.asset
WHERE d.chain_type = COALESCE(a.chain_type, c.chain_type)
    AND d.chain_id = COALESCE(a.chain_id, c.chain_id)
    AND d.campaign_id = COALESCE(a.campaign_id, c.campaign_id)
    AND d.asset = COALESCE(a.asset, c.asset);
---
ALTER TABLE distributables
ALTER COLUMN remaining DROP DEFAULT;