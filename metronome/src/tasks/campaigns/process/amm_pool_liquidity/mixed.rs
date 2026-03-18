use anyhow::Context;
use metrom_commons::types::{
    amm_pool_liquidity_type::AmmPoolLiquidityType, campaign_target::AmmPoolLiquidityTarget,
};

use crate::{
    tasks::campaigns::process::enforce_data_source_ready,
    types::campaigns::{ProcessCampaignContext, ProcessedBundle},
};

use super::{
    concentrated::process_initialized_concentrated_amm_pool_liquidity_campaign,
    full_range::process_initialized_full_range_amm_pool_liquidity_campaign,
};

pub async fn process_mixed_amm_pool_liquidity_target(
    target: AmmPoolLiquidityTarget,
    context: ProcessCampaignContext,
) -> anyhow::Result<ProcessedBundle> {
    let ProcessCampaignContext {
        chain_type,
        chain_id,
        db,
        distribution_period,
        campaign,
        resolver_client,
        data_sources_registry,
        fixed_apr_data,
        additional_whitelist,
        additional_blacklist,
    } = context;

    let data_source = data_sources_registry
        .try_get_mixed_liquidity_processable_dex(chain_type, chain_id, &target.dex)
        .with_context(|| format!(
            "Could not find mixed liquidity data source for dex {} in chain with type {} and id {}",
            &target.dex,
            chain_type,
            chain_id
        ))?;

    enforce_data_source_ready(
        data_source,
        distribution_period.to,
        "Mixed liquidity AMM",
        &target.dex,
    )
    .await?;

    let is_concentrated = if distribution_period.needs_initialization {
        let pool = resolver_client
                .resolve_amm_pool_without_tvl(chain_type, chain_id, target.pool)
                .await
                .with_context(|| format!(
                    "Could not resolve mixed pool with id {} while trying to understand liquidity type",
                    target.pool
                ))?;

        pool.liquidity_type == AmmPoolLiquidityType::Concentrated
    } else {
        target.tick.is_some()
    };

    if is_concentrated {
        process_initialized_concentrated_amm_pool_liquidity_campaign(
            chain_type,
            chain_id,
            db,
            resolver_client,
            campaign,
            target,
            distribution_period,
            data_source,
            fixed_apr_data,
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
            target,
            distribution_period,
            data_source,
            fixed_apr_data,
            additional_whitelist,
            additional_blacklist,
        )
        .await
    }
}
