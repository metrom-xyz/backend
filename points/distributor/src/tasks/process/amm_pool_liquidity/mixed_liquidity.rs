use std::{collections::HashMap, sync::Arc};

use chrono::NaiveDateTime;
use metrom_commons::types::{BlockNumberAndTimestamp, address::Address, amm_pool_id::AmmPoolId};
use metrom_data_sources::traits::amm::mixed_liquidity::{
    MixedLiquidityAmmPool, MixedLiquidityProcessableAmmDataSource,
};
use metrom_points_commons::SupportedAmm;
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::Queryable,
    tasks::process::{
        amm_pool_liquidity::{
            concentrated_liquidity::process_initialized_concentrated_amm_pool_liquidity_campaign,
            full_range_liquidity::process_initialized_full_range_amm_pool_liquidity_campaign,
        },
        enforce_data_source_ready,
    },
    types::{
        campaign::{Campaign, PriceRange, ProcessedCampaign},
        positions::{
            ConcentratedLiquidityAmmPoolPosition, ConcentratedLiquidityAmmPoolPositions,
            FullRangeLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPositions, Positions,
        },
    },
    utils::{ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData},
};

#[allow(clippy::too_many_arguments)]
pub async fn process_mixed_amm_pool_liquidity_campaign(
    db: Arc<dyn Queryable>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn MixedLiquidityProcessableAmmDataSource,
    campaign: &Campaign,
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

    enum AmmPoolAndPositions {
        Concentrated(
            (
                ConcentratedAmmPoolPositionWeightData,
                ConcentratedLiquidityAmmPoolPositions,
            ),
        ),
        FullRange(
            (
                FullRangeAmmPoolPositionWeightData,
                FullRangeLiquidityAmmPoolPositions,
            ),
        ),
    }

    let amm_pool_and_positions = if let Some(activation_block) = activation_block {
        let amm_pool = data_source
            .fetch_mixed_pool_at_block(activation_block.number, pool_id)
            .in_current_span()
            .await?;

        match amm_pool {
            MixedLiquidityAmmPool::Concentrated(amm_pool) => {
                let data = ConcentratedAmmPoolPositionWeightData {
                    amm,
                    amm_pool,
                    invert_tokens,
                    weight_target_token,
                    resolved_token_prices: resolved_token_prices.clone(),
                    price_range,
                };

                let raw_positions = data_source
                    .as_concentrated_liquidity()
                    .fetch_concentrated_positions_at_block(activation_block.number, pool_id)
                    .in_current_span()
                    .await?;

                let mut positions = Positions::<
                    ConcentratedAmmPoolPositionWeightData,
                    ConcentratedLiquidityAmmPoolPosition,
                >::default();

                for (_, raw_position) in raw_positions.standalone {
                    positions.insert_base_position(
                        ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                            raw_position.id.clone(),
                            raw_position.owner,
                            campaign.from,
                            raw_position.lower_tick,
                            raw_position.upper_tick,
                            raw_position.liquidity,
                            raw_position.tokenized_vault_id,
                            &data,
                        )?,
                    );
                }

                for tokenized_vault in raw_positions.tokenized_vaults.into_values() {
                    for raw_position in tokenized_vault.underlying_positions_iter() {
                        positions.insert_base_position(
                            ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                                raw_position.id.clone(),
                                raw_position.owner,
                                campaign.from,
                                raw_position.lower_tick,
                                raw_position.upper_tick,
                                raw_position.liquidity,
                                raw_position.tokenized_vault_id.clone(),
                                &data,
                            )?,
                        );
                    }

                    for position in tokenized_vault.positions_iter() {
                        positions.insert_tokenized_vault_position(
                            position.owner,
                            campaign.from,
                            None,
                            None,
                            position.shares,
                            position.vault_id.clone(),
                        )?;
                    }
                }

                positions.update_weights(campaign.from, &data)?;

                AmmPoolAndPositions::Concentrated((data, positions))
            }
            MixedLiquidityAmmPool::FullRange(amm_pool) => {
                let raw_positions = data_source
                    .as_full_range_liquidity()
                    .fetch_full_range_positions_at_block(activation_block.number, pool_id)
                    .in_current_span()
                    .await?;

                let data = FullRangeAmmPoolPositionWeightData {
                    amm_pool,
                    weight_target_token,
                    resolved_token_prices: resolved_token_prices.clone(),
                };

                let mut positions = Positions::<
                    FullRangeAmmPoolPositionWeightData,
                    FullRangeLiquidityAmmPoolPosition,
                >::default();
                for (_, raw_position) in raw_positions.standalone {
                    positions.insert_base_position(
                        FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                            raw_position.owner,
                            campaign.from,
                            raw_position.virtual_weight(),
                            raw_position.tokenized_vault_id,
                            &data,
                        )?,
                    );
                }

                for tokenized_vault in raw_positions.tokenized_vaults.into_values() {
                    for raw_position in tokenized_vault.underlying_positions_iter() {
                        positions.insert_base_position(
                            FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                                raw_position.owner,
                                campaign.from,
                                raw_position.virtual_weight(),
                                raw_position.tokenized_vault_id.clone(),
                                &data,
                            )?,
                        );
                    }

                    for position in tokenized_vault.positions_iter() {
                        positions.insert_tokenized_vault_position(
                            position.owner,
                            campaign.from,
                            None,
                            None,
                            position.shares,
                            position.vault_id.clone(),
                        )?;
                    }
                }

                positions.update_weights(campaign.from, &data)?;

                AmmPoolAndPositions::FullRange((data, positions))
            }
        }
    } else if let Some((amm_pool, positions)) = db
        .get_campaign_concentrated_liquidity_amm_pool_and_positions(
            campaign.chain_type,
            campaign.chain_id,
            campaign.id,
        )
        .in_current_span()
        .await?
    {
        let data = ConcentratedAmmPoolPositionWeightData {
            amm,
            amm_pool,
            invert_tokens,
            weight_target_token,
            resolved_token_prices: resolved_token_prices.clone(),
            price_range,
        };

        AmmPoolAndPositions::Concentrated((data, positions))
    } else if let Some((amm_pool, positions)) = db
        .get_campaign_full_range_liquidity_amm_pool_and_positions(
            campaign.chain_type,
            campaign.chain_id,
            campaign.id,
        )
        .in_current_span()
        .await?
    {
        let data = FullRangeAmmPoolPositionWeightData {
            amm_pool,
            weight_target_token,
            resolved_token_prices: resolved_token_prices.clone(),
        };

        AmmPoolAndPositions::FullRange((data, positions))
    } else {
        anyhow::bail!(
            "No concentrated nor full range AMM pool and positions for campaign {} in chain with id {}",
            campaign.id,
            campaign.chain_id
        );
    };

    match amm_pool_and_positions {
        AmmPoolAndPositions::Concentrated((data, positions)) => {
            process_initialized_concentrated_amm_pool_liquidity_campaign(
                data_source.as_concentrated_liquidity(),
                resolver_client,
                campaign,
                from,
                to,
                pool_id,
                data,
                positions,
            )
            .in_current_span()
            .await
        }
        AmmPoolAndPositions::FullRange((data, positions)) => {
            process_initialized_full_range_amm_pool_liquidity_campaign(
                data_source.as_full_range_liquidity(),
                resolver_client,
                campaign,
                from,
                to,
                pool_id,
                data,
                positions,
            )
            .in_current_span()
            .await
        }
    }
}
