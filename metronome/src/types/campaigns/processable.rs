use alloy::primitives::{Address, B256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    amm::Amm, amm_pool_id::AmmPoolId, liquity_v2::LiquityV2Target, merkle_tree::RewardAssignment,
    specification::Specification,
};

#[derive(Debug)]
pub struct ProcessableAmmPool {
    pub id: AmmPoolId,
    pub amm: Amm,
    pub dex: String,
    pub tick: Option<i32>,
    pub sqrt_price_x96: Option<U256>,
}

#[derive(Debug)]
pub enum ProcessableTarget {
    AmmPoolLiquidity(ProcessableAmmPool),
    LiquityV2Debt(LiquityV2Target),
    LiquityV2StabilityPool(LiquityV2Target),
    AmpedLiquidity(Address),
}

#[derive(Debug)]
pub struct Reward {
    pub token_address: Address,
    pub amount: U256,
}

#[derive(Debug)]
pub enum ProcessableDistributables {
    Rewards(Vec<Reward>),
    Points(U256),
}

#[derive(Debug)]
pub struct ProcessableCampaign {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub target: ProcessableTarget,
    pub specification: Option<Specification>,
    pub updated_at: Option<NaiveDateTime>,
    pub distributables: ProcessableDistributables,
}

#[derive(Debug)]
pub struct ProcessableTargetedCampaign<T> {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub target: T,
    pub specification: Option<Specification>,
    pub updated_at: Option<NaiveDateTime>,
    pub distributables: ProcessableDistributables,
}

#[derive(Debug, PartialEq)]
pub struct PointAssignment {
    pub account: Address,
    pub amount: U256,
}

#[derive(Debug)]
pub enum Distributions {
    Rewards(Vec<RewardAssignment>),
    Points(Vec<PointAssignment>),
}

#[derive(Debug)]
pub struct KpiMeasurement {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub percentage: f64,
}
