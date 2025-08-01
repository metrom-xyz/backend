use metrom_commons::types::{
    address::Address, amm_pool_id::AmmPoolId, specification::KpiSpecification,
};

#[derive(Clone, Debug)]
pub struct LiquityV2MeasurableTargetFilter {
    pub brand: String,
    pub collateral: Address,
}

#[derive(Clone, Debug)]
pub enum MeasurableTarget {
    AmmPoolTvl(AmmPoolId),
    LiquityV2Debt(LiquityV2MeasurableTargetFilter),
    LiquityV2StabilityPool(LiquityV2MeasurableTargetFilter),
}

#[derive(Clone, Debug)]
pub struct MeasurableCampaign {
    pub target: MeasurableTarget,
    pub kpi_specification: KpiSpecification,
}
