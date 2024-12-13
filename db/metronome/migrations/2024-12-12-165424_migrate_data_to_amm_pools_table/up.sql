INSERT INTO amm_pools(
        chain_id,
        campaign_id,
        address,
        dex,
        amm,
        tick
    )
SELECT chain_id,
    id,
    pool_address,
    dex,
    amm,
    tick
FROM campaigns
WHERE valid = TRUE
    AND points IS NULL;