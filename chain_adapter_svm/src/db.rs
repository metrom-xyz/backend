pub mod blocks;
pub mod tokens;
pub mod transactions;

#[cfg(test)]
use std::collections::{HashMap, HashSet};

#[cfg(test)]
use anchor_lang::prelude::Pubkey;
#[cfg(test)]
use chrono::NaiveDateTime;
use metrom_commons::db::DbConnectError;
#[cfg(test)]
use metrom_commons::types::BlockNumberAndTimestamp;
#[cfg(test)]
use metrom_chain_adapter_commons::Token;
#[cfg(test)]
use solana_signature::Signature;

#[cfg(test)]
use crate::types::transactions::{Transaction, UpdatedTransaction};

pub struct Db(#[allow(unused)] deadpool_postgres::Pool);

impl Db {
    #[allow(unused)]
    pub async fn connect(
        connection_string: String,
        pool_size: usize,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            metrom_commons::db::connect(connection_string, ca_certificate_path, pool_size).await?,
        ))
    }
}

#[cfg(test)]
mockall::mock! {
    pub Db {
        pub async fn connect(
            connection_string: String,
            pool_size: usize,
            ca_certificate_path: Option<String>
        ) -> Result<Self, DbConnectError>;

        // tokens related

        pub async fn read_tokens(
            &self,
            chain_id: i32,
            addresses: &HashSet<Pubkey>,
        ) -> anyhow::Result<HashMap<Pubkey, Token>>;

        pub async fn write_tokens(
            &self,
            chain_id: i32,
            tokens: HashMap<Pubkey, Token>,
        ) -> anyhow::Result<u64>;

        // transactions related

        pub async fn get_transactions(
            &self,
            chain_id: i32,
        ) -> anyhow::Result<Vec<Transaction>>;

        pub async fn insert_transaction(
            &self,
            chain_id: i32,
            tx: Transaction,
        ) -> anyhow::Result<()>;

        pub async fn update_transactions(
            &self,
            chain_id: i32,
            deletable_signatures: Vec<Signature>,
            updated_transaction: Option<UpdatedTransaction>,
        ) -> anyhow::Result<()>;

        // blocks related

        pub async fn write_block(
            &self,
            chain_id: i32,
            number: i64,
            timestamp: NaiveDateTime,
        ) -> anyhow::Result<()>;

        pub async fn prune_blocks(
            &self,
            chain_id: i32,
            older_than: NaiveDateTime,
        ) -> anyhow::Result<u64>;

        pub async fn read_block_at_or_before(
            &self,
            chain_id: i32,
            timestamp: NaiveDateTime,
        ) -> anyhow::Result<Option<BlockNumberAndTimestamp>>;
    }
}
