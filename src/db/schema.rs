// @generated automatically by Diesel CLI.

diesel::table! {
    campaigns (chain_id, address) {
        chain_id -> Numeric,
        address -> Bytea,
        from -> Timestamp,
        to -> Timestamp,
        creation_block -> Numeric,
        update_block -> Nullable<Numeric>,
        #[max_length = 32]
        amm -> Nullable<Varchar>,
        epoch_tx_hash -> Nullable<Bytea>,
    }
}

diesel::table! {
    checkpoints (chain_id) {
        chain_id -> Numeric,
        block_number -> Numeric,
    }
}

diesel::table! {
    pool_states (chain_id, campaign_address) {
        chain_id -> Numeric,
        campaign_address -> Bytea,
        address -> Bytea,
        tick -> Numeric,
    }
}

diesel::table! {
    position_states (chain_id, campaign_address, owner, direct, lower_tick, upper_tick) {
        chain_id -> Numeric,
        campaign_address -> Bytea,
        owner -> Bytea,
        direct -> Bool,
        lower_tick -> Numeric,
        upper_tick -> Numeric,
        liquidity -> Numeric,
        weight -> Numeric,
    }
}

diesel::allow_tables_to_appear_in_same_query!(
    campaigns,
    checkpoints,
    pool_states,
    position_states,
);
