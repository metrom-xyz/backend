// @generated automatically by Diesel CLI.

diesel::table! {
    campaigns (chain_id, address) {
        chain_id -> Numeric,
        address -> Bytea,
        target_chain_id -> Numeric,
        from -> Timestamp,
        to -> Timestamp,
        pool_address -> Bytea,
        pool_tick -> Nullable<Numeric>,
        update_block_number -> Nullable<Numeric>,
        update_block_timestamp -> Nullable<Timestamp>,
        #[max_length = 32]
        amm -> Nullable<Varchar>,
    }
}

diesel::table! {
    checkpoints (chain_id) {
        chain_id -> Numeric,
        block_number -> Numeric,
    }
}

diesel::table! {
    positions (chain_id, campaign_address, subgraph_id) {
        chain_id -> Numeric,
        campaign_address -> Bytea,
        subgraph_id -> Bytea,
        owner -> Bytea,
        direct -> Bool,
        lower_tick -> Numeric,
        upper_tick -> Numeric,
        liquidity -> Numeric,
        weight -> Numeric,
        update_block -> Numeric,
    }
}

diesel::table! {
    rewards (chain_id, campaign_address) {
        chain_id -> Numeric,
        campaign_address -> Bytea,
        token -> Bytea,
        amount -> Numeric,
    }
}

diesel::allow_tables_to_appear_in_same_query!(
    campaigns,
    checkpoints,
    positions,
    rewards,
);
