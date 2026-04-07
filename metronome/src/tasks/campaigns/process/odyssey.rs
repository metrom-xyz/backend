use std::sync::Arc;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        campaign_target::{CampaignTarget, OdysseyTarget},
        chain_type::ChainType,
        positions::{BaseWeightedPosition, Positions},
    },
};

use crate::{
    constants::DURATION_7_MINUTES_AND_A_HALF_SECONDS,
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, enforce_data_source_ready, process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, DistributionPeriod,
        ProcessCampaignContext, ProcessableCampaignTarget, ProcessedBundle,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::distributor::Distributor;

impl DistributablePosition<OdysseyTarget, 1> for BaseWeightedPosition {
    fn weights(&self, _: &Campaign, _: &OdysseyTarget, _: [U256; 1]) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

#[async_trait::async_trait]
impl ProcessableCampaignTarget for OdysseyTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }

    async fn kpi_measurement(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        distribution_period: &DistributionPeriod,
    ) -> anyhow::Result<Option<f64>> {
        Ok(db
            .get_average_odyssey_strategy_asset_measurement_in_range(
                chain_type,
                chain_id,
                self.brand.clone(),
                self.strategy_id,
                self.asset,
                distribution_period.from,
                distribution_period.to,
            )
            .await?
            .map(|measurement| measurement.usd_total_deposited))
    }
}

#[async_trait::async_trait]
impl CampaignProcessor for OdysseyTarget {
    async fn process(self, context: ProcessCampaignContext) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            data_sources_registry,
            distribution_period,
            mut campaign,
            db,
            resolver_client,
            fixed_apr_data,
            additional_whitelist,
            additional_blacklist,
        } = context;

        let data_source = data_sources_registry
            .try_get_odyssey(chain_type, chain_id, &self.brand)
            .with_context(|| {
                format!(
                    "Could not get Odyssey data source for brand {} for campaign with id {}",
                    &self.brand, campaign.id
                )
            })?;

        enforce_data_source_ready(data_source, distribution_period.to, "Odyssey", &self.brand)
            .await?;

        let positions: Positions<BaseWeightedPosition> =
            if !distribution_period.needs_initialization {
                db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
                    .await?
                    .into()
            } else {
                tracing::info!("Activating campaign with id {}", campaign.id);

                let campaign_activation_block = resolver_client
                    .resolve_block_at(chain_type, chain_id, campaign.from)
                    .await?;

                let positions = data_source
                    .fetch_positions_at_block(
                        campaign_activation_block.number,
                        self.strategy_id,
                        self.asset,
                    )
                    .await?;

                campaign.updated_at = Some(campaign.from);

                positions
            };

        let ProcessedWhitelistAndBlacklist {
            whitelist,
            blacklist,
        } = process_whitelist_and_blacklist(
            campaign.specification.as_ref(),
            additional_whitelist.clone(),
            additional_blacklist.clone(),
        );

        let campaign_id = campaign.id;
        let strategy_id = self.strategy_id;
        let asset = self.asset;

        let mut distributor = Distributor::new(
            chain_type,
            chain_id,
            db,
            campaign,
            self,
            distribution_period,
            // just one partition, i.e. no partitioning supported for this campaign type
            [U256_1_000_000],
            positions,
            fixed_apr_data,
            whitelist,
            blacklist,
        )
        .await
        .with_context(|| {
            format!("Could not instantiate distributor for campaign with id {campaign_id}")
        })?;

        loop {
            let current_updated_at = distributor.campaign().updated_at.with_context(|| {
                format!(
                    "No update at is set for campaign with id {}",
                    distributor.campaign().id
                )
            })?;

            let new_updated_at = (current_updated_at + DURATION_7_MINUTES_AND_A_HALF_SECONDS)
                .min(distributor.distribution_period.to);

            let block = resolver_client
                .resolve_block_at(chain_type, chain_id, new_updated_at)
                .await
                .with_context(|| {
                    format!("Could not resolve block at timestamp {new_updated_at}")
                })?;
            let block = block.number;

            let positions = data_source
                .fetch_positions_at_block(block, strategy_id, asset)
                .await?;

            distributor.set_positions(positions);
            distributor.distribute(new_updated_at)?;
            distributor.campaign().updated_at = Some(new_updated_at);

            if new_updated_at == distributor.distribution_period.to {
                break;
            }
        }

        distributor.finalize()
    }
}
