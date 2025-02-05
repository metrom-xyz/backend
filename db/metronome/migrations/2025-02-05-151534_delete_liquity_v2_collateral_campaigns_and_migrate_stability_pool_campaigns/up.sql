DELETE FROM liquity_v2_targets t USING campaigns c
WHERE t.campaign_id = c.id
    AND c.kind = 3;
---
DROP TABLE liquity_v2_collateral_positions;
---
DELETE FROM merkle_trees m USING campaigns c
WHERE m.campaign_id = c.id
    AND c.kind = 3;
---
DELETE FROM claims cl USING campaigns ca
WHERE cl.campaign_id = ca.id
    AND ca.kind = 3;
---
DELETE FROM rewards r USING campaigns c
WHERE r.campaign_id = c.id
    AND c.kind = 3;
---
DELETE FROM campaigns
where kind = 3;
---
UPDATE campaigns
SET kind = 3
WHERE kind = 4;