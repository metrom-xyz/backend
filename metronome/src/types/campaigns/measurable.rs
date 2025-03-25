use metrom_commons::types::{amm_pool_id::AmmPoolId, specification::KpiSpecification};

#[derive(Clone, Debug)]
pub enum MeasurableTarget {
    AmmPoolTvl(AmmPoolId),
}

#[derive(Clone, Debug)]
pub struct MeasurableCampaign {
    pub target: MeasurableTarget,
    pub kpi_specification: KpiSpecification,
}
