pub mod campaigns;
pub mod indexing;
pub mod transactions;
pub mod tvl_measurements;

use std::fmt::Debug;

use metrom_commons::db::DbConnectError;
use thiserror::Error;

#[cfg(test)]
use crate::db::{
    campaigns::{
        AmmPoolLiquidityPosition, GetProcessableCampaignsError, KpiMeasurement,
        LiquityV2CollateralPosition, LiquityV2DebtPosition, MeasurableCampaign,
        ProcessableCampaign, SaveProcessedCampaignsError, SnapshottableCampaign,
        UpdateSnapshotError, UpdatedDistributions, UpdatedPositions,
    },
    indexing::{AdvanceIndexingError, IndexingBundle},
    transactions::{Transaction, UpdateTransactionsError, UpdatedTransaction},
};
#[cfg(test)]
use alloy::primitives::{Address, B256};
#[cfg(test)]
use chrono::NaiveDateTime;
#[cfg(test)]
use metrom_commons::types::merkle_tree::{MerkleTree, RewardAssignment};

const RECORDS_CHUNK_SIZE: usize = 200;

#[derive(Error, Debug)]
pub enum ReadDbError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not fetch data from the database")]
    Fetch(#[source] tokio_postgres::Error),
    #[error("Could not extract data from the query result")]
    Extract(#[source] tokio_postgres::Error),
}

#[derive(Error, Debug)]
pub enum WriteDbError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not write to the database")]
    Write(#[source] tokio_postgres::Error),
}

pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            metrom_commons::db::connect(connection_string, ca_certificate_path, 5).await?,
        ))
    }
}

#[cfg(test)]
mockall::mock! {
    pub Db {
        pub async fn connect(
            connection_string: String,
            ca_certificate_path: Option<String>
        ) -> Result<Self, DbConnectError>;

        pub async fn get_checkpoint_block_number(
            &self,
            chain_id: i32,
        ) -> Result<Option<i64>, ReadDbError>;

        pub async fn advance_indexing(
            &self,
            chain_id: i32,
            checkpoint_block: i64,
            indexing_bundles: Vec<IndexingBundle>,
        ) -> Result<(usize, usize), AdvanceIndexingError>;

        pub async fn get_measurable_campaigns(
            &self,
            chain_id: i32,
            measurement_time: NaiveDateTime,
        ) -> Result<Vec<MeasurableCampaign>, ReadDbError>;

        pub async fn get_processable_campaigns(
            &self,
            chain_id: i32,
            update_time: &NaiveDateTime,
        ) -> Result<Vec<ProcessableCampaign>, GetProcessableCampaignsError>;

        pub async fn get_snapshottable_campaigns(
            &self,
            chain_id: i32,
        ) -> Result<Vec<SnapshottableCampaign>, ReadDbError>;

        pub async fn get_campaign_amm_pool_liquidity_positions(
            &self,
            chain_id: i32,
            campaign_id: B256,
        ) -> Result<Vec<AmmPoolLiquidityPosition>, ReadDbError>;

        pub async fn get_campaign_liquity_v2_debt_positions(
            &self,
            chain_id: i32,
            campaign_id: B256,
        ) -> Result<Vec<LiquityV2DebtPosition>, ReadDbError>;

        pub async fn get_campaign_liquity_v2_collateral_positions(
            &self,
            chain_id: i32,
            campaign_id: B256,
        ) -> Result<Vec<LiquityV2CollateralPosition>, ReadDbError>;

        pub async fn get_campaign_reward_assignments(
            &self,
            chain_id: i32,
            campaign_id: B256,
        ) -> Result<Vec<RewardAssignment>, ReadDbError>;

        pub async fn save_processed_campaign(
            &self,
            chain_id: i32,
            updated_campaign: ProcessableCampaign,
            updated_distributions: UpdatedDistributions,
            updated_positions: UpdatedPositions,
            kpi_measurement: Option<KpiMeasurement>,
        ) -> Result<(), SaveProcessedCampaignsError>;

        pub async fn update_snapshot(
            &self,
            chain_id: i32,
            snapshot_time: NaiveDateTime,
            updated_campaign: SnapshottableCampaign,
            reward_assignments: Vec<RewardAssignment>,
            merkle_tree: Option<MerkleTree>,
        ) -> Result<(), UpdateSnapshotError>;

        pub async fn get_transactions_sorted_by_nonce_asc(
            &self,
            chain_id: i32,
        ) -> Result<Vec<Transaction>, ReadDbError>;

        pub async fn get_max_transactions_nonce(
            &self,
            chain_id: i32,
        ) -> Result<Option<i32>, ReadDbError>;

        pub async fn insert_transaction(
            &self,
            chain_id: i32,
            tx: Transaction,
        ) -> Result<(), WriteDbError>;

        pub async fn update_transactions(
            &self,
            chain_id: i32,
            deletable_transaction_hashes: Vec<B256>,
            updated_transaction: Option<UpdatedTransaction>,
        ) -> Result<(), UpdateTransactionsError>;

        pub async fn insert_amm_pool_tvl_measurements(
            &self,
            chain_id: i32,
            measured_at: NaiveDateTime,
            measurements: Vec<(Address, f64)>,
        ) -> Result<(), WriteDbError>;

        pub async fn get_average_amm_pool_tvl_in_range(
            &self,
            chain_id: i32,
            pool_address: Address,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> Result<Option<f64>, ReadDbError>;
    }
}
