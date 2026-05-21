ALTER TABLE distributable_usd_prices DROP CONSTRAINT distributable_usd_prices_pkey;

---
ALTER TABLE distributable_usd_prices ADD COLUMN inserted_at TIMESTAMP(0) DEFAULT now();

---
ALTER TABLE distributable_usd_prices
    ADD PRIMARY KEY (chain_type, chain_id, campaign_id, asset, inserted_at);

---
ALTER TABLE api_data DROP CONSTRAINT api_data_pkey;

---
ALTER TABLE api_data ADD COLUMN inserted_at TIMESTAMP(0) DEFAULT now();

---
ALTER TABLE api_data
    ADD PRIMARY KEY (chain_type, chain_id, campaign_id, inserted_at);

---
CREATE INDEX idx_distributable_usd_prices_latest ON distributable_usd_prices (
    chain_type,
    chain_id,
    campaign_id,
    asset,
    inserted_at DESC
) INCLUDE (usd_price);

---
CREATE INDEX idx_api_data_latest ON api_data (
    chain_type,
    chain_id,
    campaign_id,
    inserted_at DESC
) INCLUDE (apr, daily_usd_rewards, usd_tvl);

---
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

---
CREATE UNIQUE INDEX idx_latest_api_datas_pk
    ON latest_api_datas (chain_type, chain_id, campaign_id);

---
CREATE UNIQUE INDEX idx_latest_usd_tvl_per_group_pk
    ON latest_usd_tvl_per_group (chain_type, chain_id, group_key);
