INSERT INTO points(
        chain_id,
        campaign_id,
        amount
    )
SELECT chain_id,
    id,
    points
FROM campaigns
WHERE valid = TRUE
    AND points IS NOT NULL;