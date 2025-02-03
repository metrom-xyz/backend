use alloy::primitives::{Address, B256, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    amm::Amm, liquity_v2::LiquityV2Target, merkle_tree::RewardAssignment,
    specification::Specification,
};

#[derive(Debug)]
pub struct ProcessableAmmPool {
    pub address: Address,
    pub amm: Amm,
    pub dex: String,
    pub tick: Option<I256>,
}

pub enum ProcessableTarget {
    AmmPoolLiquidity(ProcessableAmmPool),
    LiquityV2Debt(LiquityV2Target),
    LiquityV2Collateral(LiquityV2Target),
    LiquityV2StabilityPool(LiquityV2Target),
}

pub struct Reward {
    pub token_address: Address,
    pub amount: U256,
}

pub enum ProcessableDistributables {
    Rewards(Vec<Reward>),
    Points(U256),
}

pub struct ProcessableCampaign {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub target: ProcessableTarget,
    pub specification: Option<Specification>,
    pub updated_at: Option<NaiveDateTime>,
    pub distributables: ProcessableDistributables,
}

pub struct ProcessableTargetedCampaign<T> {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub target: T,
    pub specification: Option<Specification>,
    pub updated_at: Option<NaiveDateTime>,
    pub distributables: ProcessableDistributables,
}

#[derive(PartialEq)]
pub struct PointAssignment {
    pub account: Address,
    pub amount: U256,
}

pub enum Distributions {
    Rewards(Vec<RewardAssignment>),
    Points(Vec<PointAssignment>),
}

pub struct KpiMeasurement {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub percentage: f64,
}
