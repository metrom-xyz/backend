use anyhow::Context;
use metrom_commons::types::campaign_target::AmmPoolLiquidityTarget;
use metrom_data_sources::traits::amm::mixed_liquidity::MixedLiquidityAmmPool;

use crate::{
    tasks::campaigns::process::enforce_data_source_ready,
    types::campaigns::{CampaignProcessor, ProcessCampaignContext, ProcessedBundle},
};

use super::{
    concentrated::process_initialized_concentrated_amm_pool_liquidity_campaign,
    full_range::process_initialized_full_range_amm_pool_liquidity_campaign,
};

pub struct MixedAmmPoolLiquidityMarker;

#[async_trait::async_trait]
impl CampaignProcessor<MixedAmmPoolLiquidityMarker> for AmmPoolLiquidityTarget {
    async fn process(
        mut self,
        _: MixedAmmPoolLiquidityMarker,
        context: ProcessCampaignContext,
    ) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            db,
            distribution_period,
            mut campaign,
            resolver_client,
            data_sources_registry,
            additional_whitelist,
            additional_blacklist,
        } = context;

        let data_source = data_sources_registry.try_get_mixed_liquidity_processable_dex(chain_type, chain_id, &self.dex).with_context(|| format!("Could not find mixed liquidity data source for dex {} in chain with type {} and id {}", &self.dex, chain_type, chain_id))?;

        enforce_data_source_ready(
            data_source,
            distribution_period.to,
            "Mixed liquidity AMM",
            &self.dex,
        )
        .await?;

        if distribution_period.needs_initialization {
            tracing::info!("Activating campaign with id {}", campaign.id);

            let campaign_activation_block = resolver_client
                .resolve_block_at(chain_type, chain_id, campaign.from)
                .await?;

            match data_source
                .fetch_mixed_pool_at_block(campaign_activation_block.number, self.pool)
                .await?
            {
                MixedLiquidityAmmPool::Concentrated(pool) => {
                    self.tick = Some(pool.tick);
                    self.sqrt_price_x96 = Some(pool.sqrt_price_x96);
                }
                MixedLiquidityAmmPool::FullRange(_) => {
                    // nothing needs to be done
                }
            };

            campaign.updated_at = Some(campaign.from);
        }

        if self.tick.is_some() {
            process_initialized_concentrated_amm_pool_liquidity_campaign(
                chain_type,
                chain_id,
                db,
                resolver_client,
                campaign,
                self,
                distribution_period,
                data_source,
                additional_whitelist,
                additional_blacklist,
            )
            .await
        } else {
            process_initialized_full_range_amm_pool_liquidity_campaign(
                chain_type,
                chain_id,
                db,
                resolver_client,
                campaign,
                self,
                distribution_period,
                data_source,
                additional_whitelist,
                additional_blacklist,
            )
            .await
        }
    }
}
