// @generated automatically by Diesel CLI.

diesel::table! {
    campaigns (chain_id, id) {
        chain_id -> Numeric,
        id -> Bytea,
        from -> Timestamp,
        to -> Timestamp,
        updated_at -> Nullable<Timestamp>,
        snapshotted_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    checkpoints (chain_id) {
        chain_id -> Numeric,
        block_number -> Numeric,
    }
}

diesel::table! {
    claims (chain_id, campaign_id, account, token) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        account -> Bytea,
        token -> Bytea,
        amount -> Numeric,
    }
}

diesel::table! {
    merkle_trees (chain_id, campaign_id) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        data -> Bytea,
    }
}

diesel::table! {
    ongoing_reward_assignments (chain_id, campaign_id, account, token) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        account -> Bytea,
        token -> Bytea,
        amount -> Numeric,
    }
}

diesel::table! {
    pools (chain_id, campaign_id, address) {
        campaign_chain_id -> Numeric,
        campaign_id -> Bytea,
        chain_id -> Numeric,
        address -> Bytea,
        tick -> Nullable<Numeric>,
        #[max_length = 32]
        amm -> Nullable<Varchar>,
    }
}

diesel::table! {
    positions (chain_id, campaign_id, id) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        id -> Bytea,
        owner -> Bytea,
        direct -> Bool,
        lower_tick -> Numeric,
        upper_tick -> Numeric,
        liquidity -> Numeric,
    }
}

diesel::table! {
    rewards (chain_id, campaign_id, token) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        token -> Bytea,
        amount -> Numeric,
    }
}

diesel::allow_tables_to_appear_in_same_query!(
    campaigns,
    checkpoints,
    claims,
    merkle_trees,
    ongoing_reward_assignments,
    pools,
    positions,
    rewards,
);
