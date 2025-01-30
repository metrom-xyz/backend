CREATE TABLE liquity_v2_collateral_targets (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    brand VARCHAR(64) NOT NULL,
    collaterals BYTEA [] NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0)
);
---
CREATE TABLE liquity_v2_debt_targets (
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    brand VARCHAR(64) NOT NULL,
    collaterals BYTEA [] NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id),
    CONSTRAINT positive_chain_id CHECK(chain_id >= 0)
);
---
INSERT INTO liquity_v2_collateral_targets(
        chain_id,
        campaign_id,
        brand,
        collaterals
    )
SELECT t.chain_id,
    t.campaign_id,
    t.brand,
    t.collaterals
FROM liquity_v2_targets t
    JOIN campaigns c ON c.id = t.campaign_id
    AND c.chain_id = t.chain_id
    AND c.kind = 3;
---
INSERT INTO liquity_v2_debt_targets(
        chain_id,
        campaign_id,
        brand,
        collaterals
    )
SELECT t.chain_id,
    t.campaign_id,
    t.brand,
    t.collaterals
FROM liquity_v2_targets t
    JOIN campaigns c ON c.id = t.campaign_id
    AND c.chain_id = t.chain_id
    AND c.kind = 2;
---
DROP TABLE liquity_v2_targets;
---
ALTER TABLE campaigns DROP COLUMN kind;