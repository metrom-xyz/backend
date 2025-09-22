use std::sync::Arc;

use anyhow::Context;
use metrom_commons::types::{
    address::Address,
    chain_type::ChainType,
    positions::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions},
};
use metrom_data_sources::traits::amm::{
    carbon_liquidity::CarbonAmmPoolUpdateEvent,
    concentrated_liquidity::ConcentratedLiquidityProcessableAmmDataSource,
};
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::UpdatedPositions,
    tasks::campaigns::process::{
        DistributionPeriod, ProcessedWhitelistAndBlacklist, process_whitelist_and_blacklist,
        updates_processor::UpdatesProcessor,
    },
    types::campaigns::{
        ProcessableAmmPool, ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::{
    process_kpi, processors::concentrated_liquidity::ConcentratedLiquidityUpdatesProcessor,
};

#[allow(clippy::too_many_arguments)]
pub async fn process_concentrated_amm_pool_liquidity_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    distribution_period: DistributionPeriod,
    mut campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    additional_whitelist_items: Option<Vec<Address>>,
    additional_blacklist_items: Option<Vec<Address>>,
) -> anyhow::Result<()> {
    let positions = if campaign.updated_at.is_some() {
        // TODO: this logic is temporary after the introduction of the AMM pool price info in the database, to
        // populate it the first time a campaign of this type gets processed, remove this once done
        if campaign.target.sqrt_price_x96.is_none() {
            let last_updated_at = campaign.updated_at.unwrap();

            let campaign_last_updated_at_block = resolver_client
                .resolve_block_at(chain_type, chain_id, last_updated_at)
                .await
                .with_context(|| {
                    format!("Could not resolve block at timestamp {last_updated_at}")
                })?;

            let pool_state = data_source
                .fetch_pool_state_at_block(
                    campaign_last_updated_at_block.number,
                    campaign.target.id,
                )
                .in_current_span()
                .await
                .with_context(|| {
                    format!(
                        "Could not fetch pool state at block number {}",
                        campaign_last_updated_at_block.number
                    )
                })?;

            campaign.target.sqrt_price_x96 = Some(pool_state.sqrt_price_x96);
        }

        db.get_campaign_concentrated_amm_pool_liquidity_positions(chain_type, chain_id, campaign.id)
            .in_current_span()
            .await?
    } else {
        tracing::info!("Activating campaign with id {}", campaign.id);

        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await
            .with_context(|| format!("Could not resolve block at timestamp {}", campaign.from))?;

        let pool_state = data_source
            .fetch_pool_state_at_block(campaign_activation_block.number, campaign.target.id)
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch pool state at block number {}",
                    campaign_activation_block.number
                )
            })?;
        campaign.target.tick = Some(pool_state.tick);
        campaign.target.sqrt_price_x96 = Some(pool_state.sqrt_price_x96);

        let positions = data_source
            .fetch_concentrated_positions_at_block(
                campaign_activation_block.number,
                campaign.target.id,
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch initial campaign positions at block number number {}",
                    campaign_activation_block.number
                )
            })?;

        campaign.updated_at = Some(campaign.from);

        positions
    };

    let campaign_id = campaign.id;
    process_initialized_concentrated_amm_pool_liquidity_campaign(
        chain_type,
        chain_id,
        db,
        distribution_period,
        campaign,
        data_source,
        positions,
        additional_whitelist_items,
        additional_blacklist_items,
    )
    .await
    .with_context(|| format!("Could not process initialized campaign with id {campaign_id}"))
}

#[allow(clippy::too_many_arguments)]
pub async fn process_initialized_concentrated_amm_pool_liquidity_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    distribution_period: DistributionPeriod,
    campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    positions: ConcentratedAmmPoolLiquidityPositions,
    additional_whitelist_items: Option<Vec<Address>>,
    additional_blacklist_items: Option<Vec<Address>>,
) -> anyhow::Result<()> {
    let campaign_pool_id = campaign.target.id;

    let processed_kpi = process_kpi(
        db.clone(),
        chain_type,
        chain_id,
        campaign.target.id,
        distribution_period,
        campaign.specification.as_ref(),
    )
    .in_current_span()
    .await
    .context("Could not process KPI")?;

    let ProcessedWhitelistAndBlacklist {
        whitelist,
        blacklist,
    } = process_whitelist_and_blacklist(
        campaign.specification.as_ref(),
        additional_whitelist_items.clone(),
        additional_blacklist_items.clone(),
    );

    let mut updates_processor = ConcentratedLiquidityUpdatesProcessor::new(
        chain_type,
        campaign,
        distribution_period,
        positions,
        processed_kpi,
        whitelist,
        blacklist,
    )
    .in_current_span()
    .await;

    let updates = data_source
        .fetch_concentrated_updates_in_range(
            campaign_pool_id,
            distribution_period.from,
            distribution_period.to,
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not fetch pool updates in range {} to {}",
                distribution_period.from, distribution_period.to
            )
        })?;

    for update in updates.into_iter() {
        updates_processor
            .process_update(update)
            .context("Could not process update")?;
    }

    let finalized_updates_bundle = <ConcentratedLiquidityUpdatesProcessor as UpdatesProcessor<
        ProcessableAmmPool,
        ConcentratedAmmPoolLiquidityPosition,
        CarbonAmmPoolUpdateEvent,
    >>::finalize(updates_processor)
    .context("Could not finalize updates processor")?;

    db.save_processed_campaign(
        chain_type,
        chain_id,
        ProcessableCampaign {
            id: finalized_updates_bundle.campaign.id,
            from: finalized_updates_bundle.campaign.from,
            to: finalized_updates_bundle.campaign.to,
            target: ProcessableTarget::AmmPoolLiquidity(finalized_updates_bundle.campaign.target),
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::ConcentratedAmmPoolLiquidity(finalized_updates_bundle.positions),
        additional_whitelist_items,
        additional_blacklist_items,
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
    .context("Could not store processed campaign")
}
