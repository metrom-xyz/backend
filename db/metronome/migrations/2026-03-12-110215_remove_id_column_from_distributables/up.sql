ALTER TABLE distributable_usd_prices
ADD COLUMN asset BYTEA;
---
UPDATE distributable_usd_prices p
SET asset = d.asset
FROM distributables d
WHERE p.distributable_id = d.id;
---
ALTER TABLE distributable_usd_prices
ALTER COLUMN asset
SET NOT NULL;
---
ALTER TABLE distributable_usd_prices DROP CONSTRAINT fk_distributable;
---
ALTER TABLE distributable_usd_prices
ADD CONSTRAINT fk_distributable FOREIGN KEY (chain_type, chain_id, campaign_id, asset) REFERENCES distributables(chain_type, chain_id, campaign_id, asset);
---
ALTER TABLE distributable_usd_prices DROP COLUMN distributable_id;
---
ALTER TABLE distributable_usd_prices DROP CONSTRAINT distributable_usd_prices_pkey;
---
ALTER TABLE distributable_usd_prices
ADD PRIMARY KEY (
        chain_type,
        chain_id,
        campaign_id,
        asset,
        inserted_at
    );
---
---
---
ALTER TABLE distributables DROP CONSTRAINT unique_distributable;
---
ALTER TABLE distributables DROP CONSTRAINT distributables_pkey;
---
ALTER TABLE distributables
ADD PRIMARY KEY (chain_type, chain_id, campaign_id, asset);
---
ALTER TABLE distributables DROP COLUMN id;