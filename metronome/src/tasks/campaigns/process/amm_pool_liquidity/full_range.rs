use std::sync::Arc;

use metrom_commons::types::{
    address::Address,
    chain_type::ChainType,
    positions::{BaseWeightedPosition, BaseWeightedPositions, Positions},
};
use metrom_data_sources::traits::amm::full_range_liquidity::FullRangeLiquidityProcessableAmmDataSource;
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::{
    db::UpdatedPositions,
    tasks::campaigns::process::{
        DistributionPeriod, ProcessedWhitelistAndBlacklist, enforce_data_source_ready,
        process_whitelist_and_blacklist, updates_processor::UpdatesProcessor,
    },
    types::campaigns::{
        ProcessableAmmPool, ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign,
    },
};

use super::{process_kpi, processors::full_range_liquidity::FullRangeLiquidityUpdatesProcessor};

#[allow(clippy::too_many_arguments)]
pub async fn process_full_range_amm_pool_liquidity_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    distribution_period: DistributionPeriod,
    mut campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    additional_whitelist_items: Option<Vec<Address>>,
    additional_blacklist_items: Option<Vec<Address>>,
) -> anyhow::Result<()> {
    enforce_data_source_ready(
        data_source,
        distribution_period.to,
        "Full range liquidity AMM",
        &campaign.target.dex,
    )
    .await?;

    let positions: Positions<BaseWeightedPosition> = if !distribution_period.needs_initialization {
        db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
            .in_current_span()
            .await?
            .into()
    } else {
        tracing::info!("Activating campaign with id {}", campaign.id);

        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await?;

        let positions = data_source
            .fetch_full_range_positions_at_block(
                campaign_activation_block.number,
                campaign.target.id,
            )
            .in_current_span()
            .await?;

        campaign.updated_at = Some(campaign.from);

        positions
    };

    process_initialized_full_range_amm_pool_liquidity_campaign(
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
}

#[allow(clippy::too_many_arguments)]
pub async fn process_initialized_full_range_amm_pool_liquidity_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    distribution_period: DistributionPeriod,
    campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    positions: BaseWeightedPositions,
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
    .await?;

    let ProcessedWhitelistAndBlacklist {
        whitelist,
        blacklist,
    } = process_whitelist_and_blacklist(
        campaign.specification.as_ref(),
        additional_whitelist_items.clone(),
        additional_blacklist_items.clone(),
    );

    let mut updates_processor = FullRangeLiquidityUpdatesProcessor::new(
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
        .fetch_full_range_updates_in_range(
            campaign_pool_id,
            distribution_period.from,
            distribution_period.to,
        )
        .in_current_span()
        .await?;

    for update in updates.into_iter() {
        updates_processor.process_update(update)?;
    }

    let finalized_updates_bundle = updates_processor.finalize()?;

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
        UpdatedPositions::BaseWeighted(finalized_updates_bundle.positions),
        additional_whitelist_items,
        additional_blacklist_items,
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
}
