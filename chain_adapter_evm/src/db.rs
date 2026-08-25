pub mod concentrated_amm_pools;
pub mod tokens;
pub mod transactions;

#[cfg(test)]
use std::collections::{HashMap, HashSet};

#[cfg(test)]
use alloy::primitives::{Address, B256};
#[cfg(test)]
use metrom_chain_adapter_commons::Token;
use metrom_commons::db::DbConnectError;

#[cfg(test)]
use crate::types::{
    pools::ConcentratedAmmPoolCore,
    transactions::{Transaction, UpdatedTransaction},
};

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

        // concentrated AMM pools related

        pub async fn read_concentrated_amm_pools(
            &self,
            chain_id: i32,
            addresses: &HashSet<Address>,
        ) -> anyhow::Result<HashMap<Address, ConcentratedAmmPoolCore>>;

        pub async fn write_concentrated_amm_pools(
            &self,
            chain_id: i32,
            pools: HashMap<Address, ConcentratedAmmPoolCore>,
        ) -> anyhow::Result<u64>;

        // tokens related

        pub async fn read_tokens(
            &self,
            chain_id: i32,
            addresses: &HashSet<Address>,
        ) -> anyhow::Result<HashMap<Address, Token>>;

        pub async fn write_tokens(
            &self,
            chain_id: i32,
            tokens: HashMap<Address, Token>,
        ) -> anyhow::Result<u64>;

        // transactions related

        pub async fn get_transactions_sorted_by_nonce_asc(
            &self,
            chain_id: i32,
        ) -> anyhow::Result<Vec<Transaction>>;

        pub async fn insert_transaction(
            &self,
            chain_id: i32,
            tx: Transaction,
        ) -> anyhow::Result<()>;

        pub async fn get_max_transactions_nonce(
            &self,
            chain_id: i32,
        ) -> anyhow::Result<Option<i32>>;

        pub async fn update_transactions(
            &self,
            chain_id: i32,
            deletable_transaction_hashes: Vec<B256>,
            updated_transaction: Option<UpdatedTransaction>,
        ) -> anyhow::Result<()>;
    }
}
