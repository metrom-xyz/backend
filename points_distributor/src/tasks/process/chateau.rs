use std::{collections::HashMap, sync::Arc};

use alloy::primitives::I256;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::utils::humanize_i256;

use crate::{
    data_sources::chateau::ChateauSubgraphClient,
    db::Queryable,
    distributor::Distributor,
    tasks::process::enforce_data_source_ready,
    types::{
        campaign::{Campaign, ProcessedCampaign},
        positions::{
            BasePosition, ConcentratedLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPosition,
            Positions,
        },
    },
    utils::{ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData},
};

#[allow(clippy::too_many_arguments)]
pub async fn process_chateau_net_mint_campaign(
    db: Arc<dyn Queryable>,
    chateaus_registry: Arc<HashMap<String, ChateauSubgraphClient>>,
    campaign: Campaign,
    from: NaiveDateTime,
    to: NaiveDateTime,
    brand: String,
) -> anyhow::Result<ProcessedCampaign> {
    let data_source = chateaus_registry
        .get(&brand)
        .with_context(|| format!("No Chateau with brand {} in the data source", brand.clone()))?;

    enforce_data_source_ready(data_source, to, "AMM pool net swap volume", &brand).await?;

    let campaign_chain_type = campaign.chain_type;
    let campaign_chain_id = campaign.chain_id;
    let campaign_id = campaign.id;

    let mut distributor = Distributor::from_base_positions(
        campaign,
        db.get_campaign_base_positions(campaign_chain_type, campaign_chain_id, campaign_id)
            .await?,
        None,
        true,
    );

    let events = data_source.fetch_events_in_range(from, to).await?;

    for event in events {
        distributor.distribute_points(event.timestamp)?;

        let (positions, _) = distributor.positions_with_data_mut();

        let mut delta: I256 = event.event.amount.try_into().unwrap();
        if event.event.burn {
            delta = -delta;
        }
        let delta = humanize_i256(delta, 18)?;

        if let Some(position) = positions.base_position_by_id(&event.event.from.into()) {
            position.weight += delta;
            position.minimum_weight += delta;
        } else {
            positions.insert_base_position(BasePosition {
                id: event.event.from.into(),
                owner: event.event.from,
                last_accrued_at: event.timestamp,
                weight: delta,
                minimum_weight: delta,
                tokenized_vault_id: None,
            });
        }
    }

    let finalized_bundle = distributor.finalize(to)?;

    Ok(ProcessedCampaign {
        campaign: finalized_bundle.campaign,
        concentrated_liquidity_amm_pool: None,
        full_range_liquidity_amm_pool: None,
        base_positions: finalized_bundle.positions,
        concentrated_liquidity_amm_pool_positions: Positions::<
            ConcentratedAmmPoolPositionWeightData,
            ConcentratedLiquidityAmmPoolPosition,
        >::default(),
        full_range_liquidity_amm_pool_positions: Positions::<
            FullRangeAmmPoolPositionWeightData,
            FullRangeLiquidityAmmPoolPosition,
        >::default(),
        point_distributions: finalized_bundle.distributions,
        point_distribution_snapshots: finalized_bundle.distribution_snapshots,
        usd_tvl: 0.0,
    })
}
