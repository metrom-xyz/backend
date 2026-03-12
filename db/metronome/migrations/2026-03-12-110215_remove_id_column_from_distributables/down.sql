ALTER TABLE distributables
ADD COLUMN id SERIAL;
---
ALTER TABLE distributables DROP CONSTRAINT distributables_pkey;
---
ALTER TABLE distributables
ADD PRIMARY KEY (id);
---
ALTER TABLE distributables
ADD CONSTRAINT unique_distributable UNIQUE (chain_type, chain_id, campaign_id, asset);
---
---
---
ALTER TABLE distributable_usd_prices
ADD COLUMN distributable_id INTEGER;
---
UPDATE distributable_usd_prices p
SET distributable_id = d.id
FROM distributables d
WHERE p.chain_type = d.chain_type
    AND p.chain_id = d.chain_id
    AND p.campaign_id = d.campaign_id
    AND p.asset = d.asset;
---
ALTER TABLE distributable_usd_prices DROP CONSTRAINT fk_distributable;
---
ALTER TABLE distributable_usd_prices
ADD CONSTRAINT fk_distributable FOREIGN KEY (distributable_id) REFERENCES distributables(id);
---
ALTER TABLE distributable_usd_prices DROP CONSTRAINT distributable_usd_prices_pkey;
---
ALTER TABLE distributable_usd_prices
ADD PRIMARY KEY (chain_type, chain_id, campaign_id, inserted_at);
---
ALTER TABLE distributable_usd_prices DROP COLUMN asset;