use std::sync::Arc;

use alloy::primitives::U256;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        campaign_target::{CampaignTarget, EmptyTarget},
        chain_type::ChainType,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
    },
};

use crate::{
    tasks::campaigns::process::distributor::Distributor,
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, DistributionPeriod,
        ProcessCampaignContext, ProcessableCampaignTarget, ProcessedBundle,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

impl DistributablePosition<EmptyTarget, 1> for BaseWeightedPosition {
    fn weights(&self, _: &Campaign, _: &EmptyTarget, _: [U256; 1]) -> anyhow::Result<[U256; 1]> {
        Ok([U256::ZERO])
    }
}

#[async_trait::async_trait]
impl ProcessableCampaignTarget for EmptyTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }

    async fn kpi_measurement(
        &self,
        _: ChainType,
        _: i32,
        _: Arc<Db>,
        _: &DistributionPeriod,
    ) -> anyhow::Result<Option<f64>> {
        // No KPI supported
        Ok(None)
    }
}

#[async_trait::async_trait]
impl CampaignProcessor for EmptyTarget {
    async fn process(self, context: ProcessCampaignContext) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            db,
            mut campaign,
            distribution_period,
            fixed_apr_data,
            ..
        } = context;

        if distribution_period.needs_initialization {
            tracing::info!("Activating campaign with id {}", campaign.id);
            campaign.updated_at = Some(campaign.from);
        };

        let positions: BaseWeightedPositions = vec![].into();

        Distributor::new(
            chain_type,
            chain_id,
            db.clone(),
            campaign,
            self,
            distribution_period,
            // just one partition, i.e. no partitioning supported for this campaign type
            [U256_1_000_000],
            positions,
            fixed_apr_data,
            None,
            None,
        )
        .await?
        .finalize()
    }
}
