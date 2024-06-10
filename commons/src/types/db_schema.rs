// @generated automatically by Diesel CLI.

diesel::table! {
    blacklisted_accounts (campaign_id, address) {
        campaign_id -> Bytea,
        address -> Bytea,
    }
}

diesel::table! {
    campaigns (id) {
        id -> Bytea,
        from -> Timestamp,
        to -> Timestamp,
        valid -> Bool,
        updated_at -> Nullable<Timestamp>,
        snapshotted_at -> Nullable<Timestamp>,
    }
}

diesel::table! {
    checkpoints (id) {
        id -> Int4,
        block_number -> Numeric,
    }
}

diesel::table! {
    claims (campaign_id, account, token) {
        campaign_id -> Bytea,
        account -> Bytea,
        token -> Bytea,
        amount -> Numeric,
    }
}

diesel::table! {
    merkle_trees (campaign_id) {
        campaign_id -> Bytea,
        data -> Bytea,
    }
}

diesel::table! {
    ongoing_reward_assignments (campaign_id, account, token) {
        campaign_id -> Bytea,
        account -> Bytea,
        token -> Bytea,
        amount -> Numeric,
    }
}

diesel::table! {
    pools (campaign_id, address) {
        campaign_id -> Bytea,
        address -> Bytea,
        #[max_length = 32]
        amm -> Varchar,
        tick -> Nullable<Numeric>,
    }
}

diesel::table! {
    positions (campaign_id, id) {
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
    rewards (campaign_id, token) {
        campaign_id -> Bytea,
        token -> Bytea,
        amount -> Numeric,
    }
}

diesel::table! {
    whitelisted_accounts (campaign_id, address) {
        campaign_id -> Bytea,
        address -> Bytea,
    }
}

diesel::joinable!(blacklisted_accounts -> campaigns (campaign_id));
diesel::joinable!(claims -> campaigns (campaign_id));
diesel::joinable!(merkle_trees -> campaigns (campaign_id));
diesel::joinable!(ongoing_reward_assignments -> campaigns (campaign_id));
diesel::joinable!(pools -> campaigns (campaign_id));
diesel::joinable!(positions -> campaigns (campaign_id));
diesel::joinable!(rewards -> campaigns (campaign_id));
diesel::joinable!(whitelisted_accounts -> campaigns (campaign_id));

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
