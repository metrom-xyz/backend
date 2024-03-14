// @generated automatically by Diesel CLI.

diesel::table! {
    campaigns (address, chain_id) {
        address -> Bytea,
        chain_id -> Int4,
        from_ts -> Timestamp,
        to_ts -> Timestamp,
        #[max_length = 32]
        amm -> Varchar,
        pool -> Bytea,
        last_update_block -> Nullable<Int4>,
        last_epoch_block -> Nullable<Int4>,
        epoch_tx_hash -> Nullable<Bytea>,
    }
}

diesel::table! {
    positions (pool, chain_id, subgraph_id) {
        pool -> Bytea,
        chain_id -> Int4,
        subgraph_id -> Bytea,
        direct -> Bool,
        lower_tick -> Int4,
        upper_tick -> Int4,
        liquidity -> Numeric,
        last_update_block -> Int4,
        weight -> Numeric,
    }
}

diesel::allow_tables_to_appear_in_same_query!(
    campaigns,
    positions,
);
