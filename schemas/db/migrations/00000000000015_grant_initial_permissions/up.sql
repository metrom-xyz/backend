GRANT
    SELECT,
    INSERT,
    UPDATE,
    DELETE
ON
    checkpoints,
    campaigns,
    positions,
    rewards,
    ongoing_reward_assignments,
    claims,
    merkle_trees,
    whitelists,
    blacklists,
    transactions
TO metronome;

GRANT SELECT ON ALL TABLES IN SCHEMA public TO api;

GRANT 
    SELECT,
    INSERT,
    UPDATE,
    DELETE
ON
    tokens,
    pools,
    tvl_measurements
TO kpi_tracker; 
