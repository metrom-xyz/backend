ALTER TABLE campaigns
ADD kind INTEGER DEFAULT 1;
---
UPDATE campaigns c
SET kind = 2
FROM liquity_v2_debt_targets t
WHERE c.chain_id = t.chain_id
    AND c.id = t.campaign_id;
---
UPDATE campaigns c
SET kind = 3
FROM liquity_v2_collateral_targets t
WHERE c.chain_id = t.chain_id
    AND c.id = t.campaign_id;
---
ALTER TABLE campaigns ALTER kind
SET NOT NULL;
---
CREATE TABLE liquity_v2_targets (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    brand VARCHAR(64) NOT NULL,
    collaterals BYTEA [] NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0)
);
---
INSERT INTO liquity_v2_targets(
        chain_id,
        campaign_id,
        brand,
        collaterals
    )
SELECT chain_id,
    campaign_id,
    brand,
    collaterals
FROM liquity_v2_debt_targets;
---
INSERT INTO liquity_v2_targets(
        chain_id,
        campaign_id,
        brand,
        collaterals
    )
SELECT chain_id,
    campaign_id,
    brand,
    collaterals
FROM liquity_v2_collateral_targets;
---
DROP TABLE liquity_v2_debt_targets;
---
DROP TABLE liquity_v2_collateral_targets;