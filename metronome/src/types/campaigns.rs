use std::sync::Arc;

use alloy::primitives::{B256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    campaign_target::CampaignTarget,
    chain_type::ChainType,
    distributable::Distributable,
    positions::{
        BaseWeightedPositions, BridgedWeightedPositions, ConcentratedAmmPoolLiquidityPositions,
        Position,
    },
    specification::{KpiSpecification, Specification},
};
use metrom_data_sources::{registry::DataSourcesRegistry, traits::Update};
use metrom_resolver_client::ResolverClient;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Debug, Copy, Clone)]
pub struct DistributionPeriod {
    pub needs_initialization: bool,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub duration: U256,
    pub distributable_percentage: U256,
}

#[derive(Debug)]
pub struct Campaign {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub specification: Option<Specification>,
    pub updated_at: Option<NaiveDateTime>,
    pub distributables: Vec<Distributable>,
}

pub trait DistributablePosition<T, const PARTITIONS: usize>: Position {
    fn weights(
        &self,
        campaign: &Campaign,
        target: &T,
        partition_weights: [U256; PARTITIONS],
    ) -> anyhow::Result<[U256; PARTITIONS]>;
}

pub trait StoreableCampaignTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget>;
}

pub trait StoreablePositions {
    fn into_updated(self) -> UpdatedPositions;
}

#[derive(Debug)]
pub enum UpdatedPositions {
    ConcentratedAmmPoolLiquidity(ConcentratedAmmPoolLiquidityPositions),
    BaseWeighted(BaseWeightedPositions),
    BridgedWeighted(BridgedWeightedPositions),
}

#[derive(Debug)]
pub struct ProcessedBundle {
    pub campaign: Campaign,
    pub target: Option<CampaignTarget>,
    pub positions: UpdatedPositions,
    pub assignments: Vec<Assignment>,
    pub kpi_measurement: Option<KpiMeasurement>,
    pub additional_whitelist: Option<Vec<Address>>,
    pub additional_blacklist: Option<Vec<Address>>,
}

#[async_trait::async_trait]
pub trait UpdatesProcessor<
    T: StoreableCampaignTarget,
    const PARTITIONS: usize,
    P: DistributablePosition<T, PARTITIONS>,
    E,
>: Send + Sync
{
    fn process(&mut self, update: Update<E>) -> anyhow::Result<()>;

    fn finalize(self) -> anyhow::Result<ProcessedBundle>;
}

pub struct ProcessCampaignContext {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub distribution_period: DistributionPeriod,
    pub campaign: Campaign,
    pub db: Arc<Db>,
    pub resolver_client: Arc<ResolverClient>,
    pub data_sources_registry: Arc<DataSourcesRegistry>,
    pub additional_whitelist: Option<Vec<Address>>,
    pub additional_blacklist: Option<Vec<Address>>,
}

#[async_trait::async_trait]
pub trait CampaignProcessor<A> {
    async fn process(
        self,
        action_selector: A,
        context: ProcessCampaignContext,
    ) -> anyhow::Result<ProcessedBundle>
    where
        Self: StoreableCampaignTarget + Sized;
}

#[derive(Debug)]
pub struct ProcessableBundle {
    pub campaign: Campaign,
    pub target: CampaignTarget,
}

#[derive(Debug, PartialEq)]
pub struct Assignment {
    pub asset: Option<Address>,
    pub account: Address,
    pub amount: U256,
}

#[derive(Debug)]
pub struct KpiMeasurement {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub percentage: f64,
}

#[derive(Debug)]
pub struct SnapshottableCampaign {
    pub id: B256,
    pub valid: bool,
    pub to: NaiveDateTime,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub distributables: Vec<Distributable>,
}

#[derive(Debug)]
pub struct MeasurableBundle {
    pub target: CampaignTarget,
    pub kpi_specification: KpiSpecification,
}
