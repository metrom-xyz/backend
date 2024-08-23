// @generated automatically by Diesel CLI.

diesel::table! {
    blacklists (chain_id, campaign_id) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        list -> Array<Bytea>,
    }
}

diesel::table! {
    campaigns (chain_id, id) {
        chain_id -> Numeric,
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
    checkpoints (chain_id, id) {
        chain_id -> Numeric,
        id -> Numeric,
        block_number -> Numeric,
    }
}

diesel::table! {
    claims (chain_id, campaign_id, token_address, account) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        token_address -> Bytea,
        account -> Bytea,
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
    ongoing_reward_assignments (chain_id, campaign_id, token_address, account) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        token_address -> Bytea,
        account -> Bytea,
        amount -> Numeric,
    }
}

diesel::table! {
    pools (chain_id, address) {
        chain_id -> Numeric,
        address -> Bytea,
        #[max_length = 32]
        amm -> Varchar,
        fee -> Numeric,
        token0_address -> Bytea,
        token1_address -> Bytea,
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
    rewards (chain_id, campaign_id, token_address) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        token_address -> Bytea,
        amount -> Numeric,
    }
}

diesel::table! {
    token_price_measurements (chain_id, token_address, block_number, block_timestamp) {
        chain_id -> Numeric,
        token_address -> Bytea,
        block_number -> Numeric,
        block_timestamp -> Timestamp,
        price -> Numeric,
    }
}

diesel::table! {
    tokens (chain_id, address) {
        chain_id -> Numeric,
        address -> Bytea,
        decimals -> Numeric,
        #[max_length = 64]
        symbol -> Varchar,
        #[max_length = 64]
        name -> Varchar,
    }
}

diesel::table! {
    transactions (chain_id, hash) {
        chain_id -> Numeric,
        hash -> Bytea,
        nonce -> Int4,
        body -> Jsonb,
        broadcasted_at -> Timestamp,
    }
}

diesel::table! {
    tvl_measurements (chain_id, pool_address, block_number, block_timestamp) {
        chain_id -> Numeric,
        pool_address -> Bytea,
        block_number -> Numeric,
        block_timestamp -> Timestamp,
        tvl -> Numeric,
    }
}

diesel::table! {
    whitelists (chain_id, campaign_id) {
        chain_id -> Numeric,
        campaign_id -> Bytea,
        list -> Array<Bytea>,
    }
}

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
