use alloy::primitives::B256;
use chrono::NaiveDateTime;
use metrom_commons::types::tx::Tx;

#[derive(Debug)]
pub struct Transaction {
    pub hash: B256,
    pub nonce: i32,
    pub body: Tx,
    pub broadcasted_at: NaiveDateTime,
}

#[derive(Debug)]
pub struct UpdatedTransaction {
    pub old_hash: B256,
    pub new_hash: B256,
    pub new_body: Tx,
    pub new_broadcasted_at: NaiveDateTime,
}
