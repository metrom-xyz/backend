use alloy::primitives::U256;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        campaign_target::{CampaignTarget, EmptyTarget},
        positions::{BaseWeightedPosition, BaseWeightedPositions},
    },
};

use crate::{
    tasks::campaigns::process::distributor::Distributor,
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, ProcessCampaignContext,
        ProcessedBundle, StoreableCampaignTarget,
    },
};

impl DistributablePosition<EmptyTarget, 1> for BaseWeightedPosition {
    fn weights(&self, _: &Campaign, _: &EmptyTarget, _: [U256; 1]) -> anyhow::Result<[U256; 1]> {
        Ok([U256::ZERO])
    }
}

impl StoreableCampaignTarget for EmptyTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }
}

#[async_trait::async_trait]
impl CampaignProcessor<()> for EmptyTarget {
    async fn process(
        self,
        _: (),
        context: ProcessCampaignContext,
    ) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            mut campaign,
            distribution_period,
            ..
        } = context;

        if distribution_period.needs_initialization {
            tracing::info!("Activating campaign with id {}", campaign.id);
            campaign.updated_at = Some(campaign.from);
        };

        let positions: BaseWeightedPositions = vec![].into();

        Distributor::new(
            chain_type,
            campaign,
            self,
            distribution_period,
            // just one partition, i.e. no partitioning supported for this campaign type
            [U256_1_000_000],
            positions,
            None,
            None,
            None,
        )
        .await?
        .finalize()
    }
}
