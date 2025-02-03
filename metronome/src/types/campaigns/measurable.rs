use alloy::primitives::Address;
use metrom_commons::types::specification::KpiSpecification;

#[derive(Clone, Debug)]
pub enum MeasurableTarget {
    AmmPoolTvl(Address),
}

#[derive(Clone, Debug)]
pub struct MeasurableCampaign {
    pub target: MeasurableTarget,
    pub kpi_specification: KpiSpecification,
}
