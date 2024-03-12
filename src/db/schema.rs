// @generated automatically by Diesel CLI.

diesel::table! {
    campaigns (address, chain_id) {
        address -> Bytea,
        chain_id -> Int4,
        from_ts -> Timestamp,
        to_ts -> Timestamp,
        #[max_length = 32]
        dex -> Varchar,
        pool -> Bytea,
        last_update_block -> Nullable<Int4>,
        last_epoch_block -> Nullable<Int4>,
        epoch_tx_hash -> Nullable<Bytea>,
    }
}
