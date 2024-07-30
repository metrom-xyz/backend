// @generated automatically by Diesel CLI.

diesel::table! {
    blacklists (campaign_id) {
        campaign_id -> Bytea,
        list -> Array<Bytea>,
    }
}

diesel::table! {
    campaigns (id) {
        id -> Bytea,
        from -> Timestamp,
        to -> Timestamp,
        valid -> Bool,
        created_at -> Timestamp,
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
    transactions (hash) {
        hash -> Bytea,
        nonce -> Int4,
        body -> Jsonb,
        broadcasted_at -> Timestamp,
    }
}

diesel::table! {
    tvl_measurements (id) {
        id -> Int4,
        chain_id -> Numeric,
        pool_address -> Bytea,
        created_at -> Timestamp,
        tvl -> Numeric,
    }
}

diesel::table! {
    whitelists (campaign_id) {
        campaign_id -> Bytea,
        list -> Array<Bytea>,
    }
}

diesel::joinable!(blacklists -> campaigns (campaign_id));
diesel::joinable!(claims -> campaigns (campaign_id));
diesel::joinable!(merkle_trees -> campaigns (campaign_id));
diesel::joinable!(ongoing_reward_assignments -> campaigns (campaign_id));
diesel::joinable!(pools -> campaigns (campaign_id));
diesel::joinable!(positions -> campaigns (campaign_id));
diesel::joinable!(rewards -> campaigns (campaign_id));
diesel::joinable!(whitelists -> campaigns (campaign_id));

diesel::allow_tables_to_appear_in_same_query!(
    blacklists,
    campaigns,
    checkpoints,
    claims,
    merkle_trees,
    ongoing_reward_assignments,
    pools,
    positions,
    rewards,
    transactions,
    tvl_measurements,
    whitelists,
);
