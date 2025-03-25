pub mod campaigns;
pub mod indexing;
pub mod positions;
pub mod transactions;
pub mod tvl_measurements;

use metrom_commons::{
    db::DbConnectError,
    types::positions::{
        ConcentratedAmmPoolLiquidityPosition, FullRangeAmmPoolLiquidityPosition,
        LiquityV2DebtPosition,
    },
};
use tracing::Instrument;

#[cfg(test)]
use crate::types::{
    campaigns::{
        Distributions, KpiMeasurement, MeasurableCampaign, ProcessableCampaign,
        SnapshottableCampaign,
    },
    transactions::{Transaction, UpdatedTransaction},
};
#[cfg(test)]
use alloy::primitives::B256;
#[cfg(test)]
use chrono::NaiveDateTime;
#[cfg(test)]
use indexing::IndexingBundle;
#[cfg(test)]
use metrom_commons::types::{
    amm_pool_id::AmmPoolId,
    merkle_tree::{MerkleTree, RewardAssignment},
};

#[derive(Debug)]
pub enum UpdatedPositions {
    ConcentratedAmmPoolLiquidity(Vec<ConcentratedAmmPoolLiquidityPosition>),
    FullRangeAmmPoolLiquidity(Vec<FullRangeAmmPoolLiquidityPosition>),
    LiquityV2Debt(Vec<LiquityV2DebtPosition>),
    LiquityV2StabilityPool(Vec<LiquityV2DebtPosition>),
}

pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            metrom_commons::db::connect(connection_string, ca_certificate_path, 5)
                .in_current_span()
                .await?,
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

        // indexing related

        pub async fn get_checkpoint_block_number(
            &self,
            chain_id: i32,
        ) -> anyhow::Result<Option<i64>>;

        pub async fn advance_indexing(
            &self,
            chain_id: i32,
            checkpoint_block: i64,
            indexing_bundles: Vec<IndexingBundle>,
        ) -> anyhow::Result<(usize, usize)>;

        // positions related

        pub async fn get_campaign_concentrated_amm_pool_liquidity_positions(
            &self,
            chain_id: i32,
            campaign_id: B256,
        ) -> anyhow::Result<Vec<ConcentratedAmmPoolLiquidityPosition>>;

        pub async fn get_campaign_full_range_amm_pool_liquidity_positions(
            &self,
            chain_id: i32,
            campaign_id: B256,
        ) -> anyhow::Result<Vec<FullRangeAmmPoolLiquidityPosition>>;

        pub async fn get_campaign_liquity_v2_debt_positions(
            &self,
            chain_id: i32,
            campaign_id: B256,
        ) -> anyhow::Result<Vec<LiquityV2DebtPosition>>;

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

        // tvl measurements

        pub async fn insert_amm_pool_tvl_measurements(
            &self,
            chain_id: i32,
            measured_at: NaiveDateTime,
            measurements: Vec<(AmmPoolId, f64)>,
        ) -> anyhow::Result<()>;

        pub async fn get_average_amm_pool_tvl_in_range(
            &self,
            chain_id: i32,
            pool_id: AmmPoolId,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Option<f64>>;

        // processable campaigns

        pub async fn get_processable_campaigns(
            &self,
            chain_id: i32,
            update_time: &NaiveDateTime,
        ) -> anyhow::Result<Vec<ProcessableCampaign>>;

        pub async fn save_processed_campaign(
            &self,
            chain_id: i32,
            updated_campaign: ProcessableCampaign,
            updated_distributions: Distributions,
            updated_positions: UpdatedPositions,
            kpi_reward_distribution: Option<KpiMeasurement>,
        ) -> anyhow::Result<()>;

        // measurable campaigns

        pub async fn get_measurable_campaigns(
            &self,
            chain_id: i32,
            measurement_time: NaiveDateTime,
        ) -> anyhow::Result<Vec<MeasurableCampaign>>;

        // snapshottable campaigns

        pub async fn get_snapshottable_campaigns(
            &self,
            chain_id: i32,
        ) -> anyhow::Result<Vec<SnapshottableCampaign>>;

        pub async fn get_campaign_reward_assignments(
            &self,
            chain_id: i32,
            campaign_id: B256,
        ) -> anyhow::Result<Vec<RewardAssignment>>;

        pub async fn update_snapshot(
            &self,
            chain_id: i32,
            snapshot_time: NaiveDateTime,
            updated_campaign: SnapshottableCampaign,
            reward_assignments: Vec<RewardAssignment>,
            merkle_tree: Option<MerkleTree>,
        ) -> anyhow::Result<()>;
    }
}
