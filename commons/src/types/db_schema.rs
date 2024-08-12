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
        pool_address -> Bytea,
        tick -> Nullable<Numeric>,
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
    claims (campaign_id, token, account) {
        campaign_id -> Bytea,
        token -> Bytea,
        account -> Bytea,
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
    ongoing_reward_assignments (campaign_id, token, account) {
        campaign_id -> Bytea,
        token -> Bytea,
        account -> Bytea,
        amount -> Numeric,
    }
}

diesel::table! {
    pools (address) {
        address -> Bytea,
        #[max_length = 32]
        amm -> Varchar,
        fee -> Numeric,
        token0_address -> Bytea,
        token1_address -> Bytea,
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
    token_price_measurements (token_address, block_number, block_timestamp) {
        token_address -> Bytea,
        block_number -> Numeric,
        block_timestamp -> Timestamp,
        price -> Numeric,
    }
}

diesel::table! {
    tokens (address) {
        address -> Bytea,
        decimals -> Numeric,
        #[max_length = 64]
        symbol -> Varchar,
        #[max_length = 64]
        name -> Varchar,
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
    tvl_measurements (pool_address, block_number, block_timestamp) {
        pool_address -> Bytea,
        block_number -> Numeric,
        block_timestamp -> Timestamp,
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
diesel::joinable!(campaigns -> pools (pool_address));
diesel::joinable!(claims -> campaigns (campaign_id));
diesel::joinable!(claims -> tokens (token));
diesel::joinable!(merkle_trees -> campaigns (campaign_id));
diesel::joinable!(ongoing_reward_assignments -> campaigns (campaign_id));
diesel::joinable!(positions -> campaigns (campaign_id));
diesel::joinable!(rewards -> campaigns (campaign_id));
diesel::joinable!(rewards -> tokens (token));
diesel::joinable!(token_price_measurements -> tokens (token_address));
diesel::joinable!(tvl_measurements -> pools (pool_address));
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
    token_price_measurements,
    tokens,
    transactions,
    tvl_measurements,
    whitelists,
);
