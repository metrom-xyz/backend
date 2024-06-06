// @generated automatically by Diesel CLI.

diesel::table! {
    blacklisted_accounts (chain_id, campaign_id, address) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        address -> Bytea,
    }
}

diesel::table! {
    campaigns (chain_id, id) {
        chain_id -> Numeric,
        id -> Bytea,
        from -> Timestamp,
        to -> Timestamp,
        valid -> Bool,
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
    pools (campaign_chain_id, campaign_id, address) {
        campaign_chain_id -> Numeric,
        campaign_id -> Bytea,
        address -> Bytea,
        #[max_length = 32]
        amm -> Varchar,
        tick -> Nullable<Numeric>,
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

diesel::table! {
    whitelisted_accounts (chain_id, campaign_id, address) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        address -> Bytea,
    }
}

diesel::allow_tables_to_appear_in_same_query!(
    blacklisted_accounts,
    campaigns,
    checkpoints,
    claims,
    merkle_trees,
    ongoing_reward_assignments,
    pools,
    positions,
    rewards,
    whitelisted_accounts,
);
