use std::sync::Arc;

use alloy::primitives::U256;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, chain_type::ChainType, positions::BaseWeightedPosition,
};
use metrom_data_sources::traits::{BaseUpdateEvent, Update};
use tracing::Instrument;

use crate::{
    db::UpdatedPositions,
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, distribution_period::process_distribution_period,
        process_whitelist_and_blacklist, updates_processor::UpdatesProcessor,
    },
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::{
    distribution_period::DistributionPeriod,
    distributor::{DistributablePosition, Distributor, FinalizedDistributionsBundle},
};

impl DistributablePosition<()> for BaseWeightedPosition {
    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(&self, _campaign: &ProcessableTargetedCampaign<()>) -> anyhow::Result<U256> {
        Ok(self.virtual_weight())
    }
}

#[allow(unused)]
pub struct EmptyUpdatesProcessor(Distributor<(), BaseWeightedPosition>);

impl EmptyUpdatesProcessor {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<()>,
        distribution_period: DistributionPeriod,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> Self {
        Self(
            Distributor::new(
                chain_type,
                campaign,
                distribution_period,
                vec![].into(),
                // No KPI is supported for empty campaigns
                None,
                whitelist,
                blacklist,
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<(), BaseWeightedPosition, BaseUpdateEvent> for EmptyUpdatesProcessor {
    fn process_update(&mut self, _: Update<BaseUpdateEvent>) -> anyhow::Result<()> {
        // do nothing
        Ok(())
    }

    fn finalize(self) -> anyhow::Result<FinalizedDistributionsBundle<(), BaseWeightedPosition>> {
        self.0.finalize()
    }
}

pub async fn process_empty_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<()>,
) -> anyhow::Result<()> {
    if campaign.updated_at.is_none() {
        tracing::info!("Activating campaign with id {}", campaign.id);
        campaign.updated_at = Some(campaign.from);
    };

    let distribution_period = process_distribution_period(&campaign, to_timestamp)?;

    if distribution_period.duration == 0.0 {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let ProcessedWhitelistAndBlacklist {
        whitelist,
        blacklist,
    } = process_whitelist_and_blacklist(campaign.specification.as_ref(), None, None);

    let finalized_updates_bundle = EmptyUpdatesProcessor::new(
        chain_type,
        campaign,
        distribution_period,
        whitelist,
        blacklist,
    )
    .in_current_span()
    .await
    .finalize()?;

    db.save_processed_campaign(
        chain_type,
        chain_id,
        ProcessableCampaign {
            id: finalized_updates_bundle.campaign.id,
            from: finalized_updates_bundle.campaign.from,
            to: finalized_updates_bundle.campaign.to,
            target: ProcessableTarget::Empty,
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::BaseWeighted(finalized_updates_bundle.positions),
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
}
