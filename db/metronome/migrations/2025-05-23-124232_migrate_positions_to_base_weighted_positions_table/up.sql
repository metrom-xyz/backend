INSERT INTO base_weighted_positions(
        chain_id,
        campaign_id,
        id,
        owner,
        weight
    )
SELECT chain_id,
    campaign_id,
    owner,
    owner,
    liquidity
FROM full_range_amm_pool_liquidity_positions;
---
INSERT INTO base_weighted_positions(
        chain_id,
        campaign_id,
        id,
        owner,
        weight
    )
SELECT chain_id,
    campaign_id,
    id,
    owner,
    debt
FROM liquity_v2_debt_positions;