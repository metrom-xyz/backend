pub mod aave_v3_measurements;
pub mod campaigns;
pub mod indexing;
pub mod liquity_v2_measurements;
pub mod positions;
pub mod tvl_measurements;

use metrom_commons::db::DbConnectError;

#[cfg(test)]
use crate::{
    db::{
        aave_v3_measurements::{
            AaveV3CollateralMeasurement, InsertableAaveV3CollateralMeasurement,
            InsertableAaveV3UsdNetSupplyMeasurement, InsertableOdysseyStrategyAssetMeasurement,
            OdysseyStrategyAssetMeasurement,
        },
        campaigns::process::KindFilter,
        liquity_v2_measurements::InsertableLiquityV2CollateralMeasurement,
    },
    types::campaigns::{
        MeasurableBundle, ProcessableBundle, ProcessedBundle, SnapshottableCampaign,
    },
};
#[cfg(test)]
use alloy::primitives::B256;
#[cfg(test)]
use chrono::NaiveDateTime;
#[cfg(test)]
use indexing::IndexingBundle;
#[cfg(test)]
use metrom_commons::types::{
    address::Address,
    amm_pool_id::AmmPoolId,
    chain_type::ChainType,
    merkle_tree::{MerkleTree, RewardAssignment},
    positions::{
        BaseWeightedPosition, BridgedWeightedPosition, ConcentratedAmmPoolLiquidityPositions,
    },
};

pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
        pool_size: usize,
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
            ca_certificate_path: Option<String>,
            pool_size: usize
        ) -> Result<Self, DbConnectError>;

        // indexing related

        pub async fn get_checkpoint_block_number(
            &self,
            chain_type: ChainType,
            chain_id: i32,
        ) -> anyhow::Result<Option<i64>>;

        pub async fn advance_indexing(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            checkpoint_block: i64,
            indexing_bundles: Vec<IndexingBundle>,
        ) -> anyhow::Result<(usize, usize)>;

        // positions related

        pub async fn get_campaign_concentrated_amm_pool_liquidity_positions(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            campaign_id: B256,
        ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions>;

        pub async fn get_campaign_base_weighted_positions(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            campaign_id: B256,
        ) -> anyhow::Result<Vec<BaseWeightedPosition>>;

        pub async fn get_campaign_bridged_weighted_positions(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            campaign_id: B256,
        ) -> anyhow::Result<Vec<BridgedWeightedPosition>>;

        pub async fn get_campaign_additional_whitelist(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            campaign_id: B256,
        ) -> anyhow::Result<Vec<Address>>;

        pub async fn get_campaign_additional_blacklist(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            campaign_id: B256,
        ) -> anyhow::Result<Vec<Address>>;

        // tvl measurements

        pub async fn insert_amm_pool_tvl_measurements(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            measured_at: NaiveDateTime,
            measurements: Vec<(AmmPoolId, f64)>,
        ) -> anyhow::Result<()>;

        pub async fn get_average_amm_pool_tvl_in_range(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            pool_id: AmmPoolId,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Option<f64>>;

        // liquity v2 measurements

        pub async fn insert_liquity_v2_collateral_measurements(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            measured_at: NaiveDateTime,
            measurements: Vec<InsertableLiquityV2CollateralMeasurement>,
        ) -> anyhow::Result<()>;

        pub async fn get_average_liquity_v2_collateral_measurements_in_range(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            brand: String,
            address: Address,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Option<(f64, f64)>>;

        // aave v3 measurements

        pub async fn insert_aave_v3_collateral_measurements(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            measured_at: NaiveDateTime,
            measurements: Vec<InsertableAaveV3CollateralMeasurement>,
        ) -> anyhow::Result<()>;

        pub async fn insert_aave_v3_usd_net_supply_measurements(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            measured_at: NaiveDateTime,
            measurements: Vec<InsertableAaveV3UsdNetSupplyMeasurement>,
        ) -> anyhow::Result<()>;

        #[allow(clippy::too_many_arguments)]
        pub async fn get_average_aave_v3_collateral_measurement_in_range(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            brand: String,
            market: Address,
            collateral: Address,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Option<AaveV3CollateralMeasurement>>;

        #[allow(clippy::too_many_arguments)]
        pub async fn get_average_aave_v3_usd_net_supply_measurement_in_range(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            brand: String,
            market: Address,
            collateral: Address,
            blacklisted_cross_borrow_collaterals: Vec<Address>,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Option<f64>>;

        pub async fn insert_odyssey_strategy_asset_measurements(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            measured_at: NaiveDateTime,
            measurements: Vec<InsertableOdysseyStrategyAssetMeasurement>,
        ) -> anyhow::Result<()>;

        #[allow(clippy::too_many_arguments)]
        pub async fn get_average_odyssey_strategy_asset_measurement_in_range(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            brand: String,
            strategy_id: i32,
            asset: Address,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Option<OdysseyStrategyAssetMeasurement>>;

        // processable campaigns

        pub async fn get_processable_bundles(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            update_time: &NaiveDateTime,
            kind_filter: Option<KindFilter>,
        ) -> anyhow::Result<Vec<ProcessableBundle>>;

        pub async fn save_processed_bundle(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            processed_bundle: ProcessedBundle,
        ) -> anyhow::Result<()>;

        // measurable campaigns

        pub async fn get_measurable_bundles(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            measurement_time: NaiveDateTime,
        ) -> anyhow::Result<Vec<MeasurableBundle>>;

        // snapshottable campaigns

        pub async fn get_snapshottable_campaigns(
            &self,
            chain_type: ChainType,
            chain_id: i32,
        ) -> anyhow::Result<Vec<SnapshottableCampaign>>;

        pub async fn get_campaign_reward_assignments(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            campaign_id: B256,
        ) -> anyhow::Result<Vec<RewardAssignment>>;

        pub async fn update_snapshot(
            &self,
            chain_type: ChainType,
            chain_id: i32,
            snapshot_time: NaiveDateTime,
            updated_campaign: SnapshottableCampaign,
            reward_assignments: Vec<RewardAssignment>,
            merkle_tree: Option<MerkleTree>,
        ) -> anyhow::Result<()>;
    }
}
