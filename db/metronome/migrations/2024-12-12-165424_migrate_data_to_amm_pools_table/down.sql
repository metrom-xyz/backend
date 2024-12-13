UPDATE campaigns
SET pool_address = u.address,
    dex = u.dex,
    amm = u.amm,
    tick = u.tick
FROM (
        SELECT chain_id,
            campaign_id,
            address,
            dex,
            amm,
            tick
        FROM amm_pools
    ) AS u
WHERE campaigns.chain_id = u.chain_id
    AND campaigns.id = u.campaign_id;