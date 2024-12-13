UPDATE campaigns
SET points = u.amount
FROM (
        SELECT chain_id,
            campaign_id,
            amount
        FROM points
    ) AS u
WHERE campaigns.chain_id = u.chain_id
    AND campaigns.id = u.campaign_id;