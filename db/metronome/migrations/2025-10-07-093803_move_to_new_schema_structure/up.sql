-- Make campaign's kind column nullable
ALTER TABLE campaigns
ALTER COLUMN kind DROP NOT NULL;
-- Alter claim's token_address column nullable
ALTER TABLE claims
    RENAME COLUMN token_address TO asset;
-- Create and populate distributables table
CREATE TABLE distributables (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    id SERIAL PRIMARY KEY,
    asset BYTEA,
    amount NUMERIC NOT NULL,
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id),
    CONSTRAINT unique_distributable UNIQUE (chain_type, chain_id, campaign_id, asset)
);
---
INSERT INTO distributables(
        chain_type,
        chain_id,
        campaign_id,
        asset,
        amount
    )
SELECT chain_type,
    chain_id,
    campaign_id,
    token_address,
    amount
FROM rewards;
---
INSERT INTO distributables(
        chain_type,
        chain_id,
        campaign_id,
        asset,
        amount
    )
SELECT chain_type,
    chain_id,
    campaign_id,
    NULL,
    amount
FROM points;
-- Create and populate assignments table
CREATE TABLE assignments (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    id SERIAL PRIMARY KEY,
    account BYTEA NOT NULL,
    asset BYTEA,
    amount NUMERIC NOT NULL,
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id),
    CONSTRAINT unique_assignment UNIQUE (
        chain_type,
        chain_id,
        campaign_id,
        asset,
        account
    )
);
---
INSERT INTO assignments(
        chain_type,
        chain_id,
        campaign_id,
        account,
        asset,
        amount
    )
SELECT chain_type,
    chain_id,
    campaign_id,
    account,
    token_address,
    amount
FROM reward_assignments;
---
INSERT INTO assignments(
        chain_type,
        chain_id,
        campaign_id,
        account,
        asset,
        amount
    )
SELECT chain_type,
    chain_id,
    campaign_id,
    account,
    NULL,
    amount
FROM point_assignments;
-- Create and populate campaign targets table
CREATE TABLE campaign_targets (
    campaign_chain_type VARCHAR(32) NOT NULL,
    campaign_chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    body JSONB NOT NULL,
    PRIMARY KEY (
        campaign_chain_type,
        campaign_chain_id,
        campaign_id
    ),
    CONSTRAINT fk_campaign FOREIGN KEY (
        campaign_chain_type,
        campaign_chain_id,
        campaign_id
    ) REFERENCES campaigns(chain_type, chain_id, id)
);
---
INSERT INTO campaign_targets(
        campaign_chain_type,
        campaign_chain_id,
        campaign_id,
        chain_type,
        chain_id,
        body
    )
SELECT t.chain_type,
    t.chain_id,
    t.campaign_id,
    t.chain_type,
    t.chain_id,
    jsonb_build_object(
        'type',
        CASE
            WHEN c.kind = 1 THEN 'amm-pool-liquidity'
            ELSE 'jumper-whitelisted-amm-pool-liquidity'
        END,
        'amm',
        t.amm,
        'dex',
        t.dex,
        'pool',
        t.id,
        'tick',
        t.tick,
        'sqrt_price_x96',
        t.sqrt_price_x96::TEXT
    ) AS body
FROM campaigns c
    JOIN amm_pools t ON c.chain_type = t.chain_type
    AND c.chain_id = t.chain_id
    AND c.id = t.campaign_id;
---
INSERT INTO campaign_targets(
        campaign_chain_type,
        campaign_chain_id,
        campaign_id,
        chain_type,
        chain_id,
        body
    )
SELECT t.chain_type,
    t.chain_id,
    t.campaign_id,
    t.chain_type,
    t.chain_id,
    jsonb_build_object(
        'type',
        CASE
            WHEN c.kind = 2 THEN 'liquity-v2-debt'
            ELSE 'liquity-v2-stability-pool'
        END,
        'brand',
        t.brand,
        'collateral',
        t.collateral_address
    ) AS body
FROM campaigns c
    JOIN liquity_v2_targets t ON c.chain_type = t.chain_type
    AND c.chain_id = t.chain_id
    AND c.id = t.campaign_id;
---
INSERT INTO campaign_targets(
        campaign_chain_type,
        campaign_chain_id,
        campaign_id,
        chain_type,
        chain_id,
        body
    )
SELECT chain_type,
    chain_id,
    campaign_id,
    chain_type,
    chain_id,
    jsonb_build_object(
        'type',
        'gmx-v1-liquidity',
        'brand',
        brand
    ) AS body
FROM gmx_v1_targets;
---
INSERT INTO campaign_targets(
        campaign_chain_type,
        campaign_chain_id,
        campaign_id,
        chain_type,
        chain_id,
        body
    )
SELECT t.chain_type,
    t.chain_id,
    t.campaign_id,
    t.chain_type,
    t.chain_id,
    jsonb_build_object(
        'type',
        CASE
            WHEN c.kind = 6 THEN 'aave-v3-supply'
            WHEN c.kind = 7 THEN 'aave-v3-borrow'
            ELSE 'aave-v3-net-supply'
        END,
        'brand',
        t.brand,
        'market',
        t.market_address,
        'collateral',
        t.collateral_address
    ) AS body
FROM campaigns c
    JOIN aave_v3_targets t ON c.chain_type = t.chain_type
    AND c.chain_id = t.chain_id
    AND c.id = t.campaign_id;
---
INSERT INTO campaign_targets(
        campaign_chain_type,
        campaign_chain_id,
        campaign_id,
        chain_type,
        chain_id,
        body
    )
SELECT chain_type,
    chain_id,
    campaign_id,
    chain_type,
    chain_id,
    jsonb_build_object(
        'type',
        'aave-v3-bridge-and-supply',
        'bridge_brand',
        bridge_brand,
        'aave_v3_brand',
        aave_v3_brand,
        'aave_v3_market',
        aave_v3_market_address,
        'aave_v3_collateral',
        aave_v3_collateral_address,
        'boosting_factor',
        boosting_factor::TEXT
    ) AS body
FROM aave_v3_bridge_and_supply_targets;
---
INSERT INTO campaign_targets(
        campaign_chain_type,
        campaign_chain_id,
        campaign_id,
        chain_type,
        chain_id,
        body
    )
SELECT chain_type,
    chain_id,
    campaign_id,
    chain_type,
    chain_id,
    jsonb_build_object(
        'type',
        'hold-fungible-asset',
        'asset',
        asset_address,
        'staking_assets',
        staking_asset_addresses
    ) AS body
FROM hold_fungible_asset_targets;