-- Make campaign's kind column nullable
ALTER TABLE campaigns
ALTER COLUMN kind DROP NOT NULL;
-- Create and populate distributables table
CREATE TABLE distributables (
    chain_type VARCHAR(32) NOT NULL,
    chain_id INTEGER NOT NULL,
    campaign_id BYTEA NOT NULL,
    asset BYTEA,
    amount NUMERIC NOT NULL,
    PRIMARY KEY (chain_type, chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_type, chain_id, campaign_id) REFERENCES campaigns(chain_type, chain_id, id)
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
    chain_id campaign_id,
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
    chain_id campaign_id,
    NULL,
    amount
FROM points;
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
SELECT chain_type,
    chain_id,
    campaign_id,
    chain_type,
    chain_id,
    jsonb_build_object(
        'amm',
        amm,
        'dex',
        dex,
        'pool',
        id,
        'tick',
        tick,
        'sqrt_price_x96',
        sqrt_price_x96
    ) AS body
FROM amm_pools;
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
        'brand',
        brand,
        'collateral',
        collateral_address
    ) AS body
FROM liquity_v2_targets;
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
    jsonb_build_object('brand', brand) AS body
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
SELECT chain_type,
    chain_id,
    campaign_id,
    chain_type,
    chain_id,
    jsonb_build_object(
        'brand',
        brand,
        'market',
        market_address,
        'collateral',
        collateral_address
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
SELECT chain_type,
    chain_id,
    campaign_id,
    chain_type,
    chain_id,
    jsonb_build_object(
        'brand',
        brand,
        'market',
        market_address,
        'collateral',
        collateral_address
    ) AS body
FROM aave_v3_targets;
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
        'asset',
        asset_address,
        'staking_assets',
        staking_asset_addresses
    ) AS body
FROM hold_fungible_asset_targets;