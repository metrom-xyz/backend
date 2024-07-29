// @generated automatically by Diesel CLI.

diesel::table! {
    tvl_measurements (id) {
        id -> Int4,
        chain_id -> Numeric,
        pool_address -> Bytea,
        created_at -> Timestamp,
        tvl -> Numeric,
    }
}
