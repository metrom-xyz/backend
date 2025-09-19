use std::sync::Arc;

use anyhow::Context;
use metrom_commons::types::{
    address::Address, chain_type::ChainType, positions::MixedAmmPoolLiquidityPositions,
};
use metrom_data_sources::traits::amm::mixed_liquidity::MixedLiquidityProcessableAmmDataSource;
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    tasks::campaigns::process::distribution_period::DistributionPeriod,
    types::campaigns::{ProcessableAmmPool, ProcessableTargetedCampaign},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::{
    concentrated::process_initialized_concentrated_amm_pool_liquidity_campaign,
    full_range::process_initialized_full_range_amm_pool_liquidity_campaign,
};

#[allow(clippy::too_many_arguments)]
pub async fn process_mixed_amm_pool_liquidity_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    distribution_period: DistributionPeriod,
    mut campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn MixedLiquidityProcessableAmmDataSource,
    additional_whitelist_items: Option<Vec<Address>>,
    additional_blacklist_items: Option<Vec<Address>>,
) -> anyhow::Result<()> {
    let positions = if campaign.updated_at.is_some() {
        let positions = db
            .get_campaign_concentrated_amm_pool_liquidity_positions(
                chain_type,
                chain_id,
                campaign.id,
            )
            .in_current_span()
            .await?;
        if !positions.is_empty() {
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

            MixedAmmPoolLiquidityPositions::Concentrated(positions)
        } else {
            MixedAmmPoolLiquidityPositions::FullRange(
                db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
                    .in_current_span()
                    .await?
                    .into(),
            )
        }
    } else {
        tracing::info!("Activating campaign with id {}", campaign.id);

        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await?;

        let positions =
            <dyn MixedLiquidityProcessableAmmDataSource as MixedLiquidityProcessableAmmDataSource>::fetch_mixed_positions_at_block(
                data_source,
                campaign_activation_block.number,
                campaign.target.id,
            )
            .in_current_span()
            .await?;

        if let MixedAmmPoolLiquidityPositions::Concentrated(_) = positions {
            let pool_state = data_source
                .fetch_pool_state_at_block(campaign_activation_block.number, campaign.target.id)
                .in_current_span()
                .await?;
            campaign.target.tick = Some(pool_state.tick);
            campaign.target.sqrt_price_x96 = Some(pool_state.sqrt_price_x96);
        }

        campaign.updated_at = Some(campaign.from);

        positions
    };

    match positions {
        MixedAmmPoolLiquidityPositions::Concentrated(positions) => {
            process_initialized_concentrated_amm_pool_liquidity_campaign(
                chain_type,
                chain_id,
                db,
                distribution_period,
                campaign,
                data_source.as_concentrated_liquidity(),
                positions,
                additional_whitelist_items,
                additional_blacklist_items,
            )
            .await
        }
        MixedAmmPoolLiquidityPositions::FullRange(positions) => {
            process_initialized_full_range_amm_pool_liquidity_campaign(
                chain_type,
                chain_id,
                db,
                distribution_period,
                campaign,
                data_source.as_full_range_liquidity(),
                positions,
                additional_whitelist_items,
                additional_blacklist_items,
            )
            .await
        }
    }
}
