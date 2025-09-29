use std::sync::Arc;

use metrom_commons::types::{
    aave_v3::AaveV3Target,
    address::Address,
    chain_type::ChainType,
    positions::{BaseWeightedPosition, Positions},
};
use metrom_data_sources::traits::aave_v3::AaveV3DataSource;
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::UpdatedPositions,
    tasks::campaigns::process::{
        DistributionPeriod, ProcessedWhitelistAndBlacklist,
        aave_v3::{AaveV3Action, BaseProcessor, process_kpi},
        enforce_data_source_ready, process_whitelist_and_blacklist,
    },
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

use super::super::updates_processor::UpdatesProcessor;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[allow(clippy::too_many_arguments)]
pub async fn process_aave_v3_supply_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    distribution_period: DistributionPeriod,
    mut campaign: ProcessableTargetedCampaign<AaveV3Target>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn AaveV3DataSource,
    additional_whitelist_items: Option<Vec<Address>>,
    additional_blacklist_items: Option<Vec<Address>>,
) -> anyhow::Result<()> {
    enforce_data_source_ready(
        data_source,
        distribution_period.to,
        "Aave v3",
        &campaign.target.brand,
    )
    .await?;

    let positions: Positions<BaseWeightedPosition> = if !distribution_period.needs_initialization {
        db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
            .in_current_span()
            .await?
            .into()
    } else {
        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await?;

        let positions = data_source
            .fetch_supply_positions_at_block(
                campaign_activation_block.number,
                campaign.target.market,
                campaign.target.collateral,
            )
            .in_current_span()
            .await?;

        campaign.updated_at = Some(campaign.from);

        positions
    };

    let market_address = campaign.target.market;
    let collateral_address = campaign.target.collateral;

    let processed_kpi = process_kpi(
        db.clone(),
        chain_type,
        chain_id,
        campaign.target.brand.clone(),
        market_address,
        collateral_address,
        distribution_period,
        campaign.specification.as_ref(),
        AaveV3Action::Supply,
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

    let mut updates_processor = Box::new(
        BaseProcessor::new(
            chain_type,
            campaign,
            distribution_period,
            positions,
            Some(processed_kpi),
            whitelist,
            blacklist,
        )
        .in_current_span()
        .await,
    );

    let updates = data_source
        .fetch_supply_updates_in_range(
            distribution_period.from,
            distribution_period.to,
            market_address,
            collateral_address,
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
            target: ProcessableTarget::AaveV3Supply(finalized_updates_bundle.campaign.target),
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
