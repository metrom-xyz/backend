ALTER TABLE distributable_usd_prices DROP CONSTRAINT distributable_usd_prices_pkey;
ALTER TABLE distributable_usd_prices
ADD PRIMARY KEY (
        chain_type,
        chain_id,
        campaign_id,
        distributable_id,
        inserted_at
    );