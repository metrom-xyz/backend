use std::{collections::HashMap, sync::Arc};

use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    BlockNumberAndTimestamp, address::Address, amm_pool_id::AmmPoolId,
    amm_pool_liquidity_type::AmmPoolLiquidityType,
};
use metrom_data_sources::traits::amm::mixed_liquidity::MixedLiquidityProcessableAmmDataSource;
use metrom_points_commons::SupportedAmm;
use metrom_resolver_client::ResolverClient;

use crate::{
    db::Queryable,
    tasks::process::{
        amm_pool_liquidity::{
            concentrated_liquidity::process_concentrated_amm_pool_liquidity_campaign,
            full_range_liquidity::process_full_range_amm_pool_liquidity_campaign,
        },
        enforce_data_source_ready,
    },
    types::campaign::{Campaign, PriceRange, ProcessedCampaign},
};

#[allow(clippy::too_many_arguments)]
pub async fn process_mixed_amm_pool_liquidity_campaign(
    db: Arc<dyn Queryable>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn MixedLiquidityProcessableAmmDataSource,
    campaign: Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<BlockNumberAndTimestamp>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    dex: &String,
    amm: SupportedAmm,
    pool_id: AmmPoolId,
    invert_tokens: bool,
    weight_target_token: Option<Address>,
    price_range: Option<PriceRange>,
) -> anyhow::Result<ProcessedCampaign> {
    enforce_data_source_ready(data_source, to, "Mixed liquidity AMM", dex).await?;

    let pool = resolver_client
        .resolve_amm_pool_without_tvl(campaign.chain_type, campaign.chain_id, pool_id)
        .await
        .with_context(|| format!(
            "Could not resolve mixed pool with id {pool_id} while trying to understand liquidity type"
        ))?;

    if pool.liquidity_type == AmmPoolLiquidityType::Concentrated {
        process_full_range_amm_pool_liquidity_campaign(
            db,
            data_source,
            campaign,
            resolver_client,
            resolved_token_prices,
            activation_block,
            from,
            to,
            dex,
            pool_id,
            weight_target_token,
        )
        .await
    } else {
        process_concentrated_amm_pool_liquidity_campaign(
            db,
            resolver_client,
            data_source,
            campaign,
            resolved_token_prices,
            activation_block,
            from,
            to,
            dex,
            amm,
            pool_id,
            invert_tokens,
            weight_target_token,
            price_range,
        )
        .await
    }
}
