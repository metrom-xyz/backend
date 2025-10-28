use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{BlockNumberAndTimestamp, address::Address, amm_pool_id::AmmPoolId};
use metrom_data_sources::traits::{
    alm::TokenizedVaultUpdateEvent,
    amm::concentrated_liquidity::{
        ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityProcessableAmmDataSource,
    },
};
use metrom_points_commons::SupportedAmm;
use metrom_resolver_client::ResolverClient;
use tokio::try_join;
use tracing::Instrument;

use crate::{
    db::Queryable,
    distributor::Distributor,
    tasks::process::enforce_data_source_ready,
    types::{
        campaign::{Campaign, PriceRange, ProcessedCampaign},
        positions::{
            BasePosition, ConcentratedLiquidityAmmPoolPosition,
            ConcentratedLiquidityAmmPoolPositions, FullRangeLiquidityAmmPoolPosition, Positions,
            TokenizedVaultUnderlyingPosition,
        },
    },
    utils::{ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData},
};

#[allow(clippy::too_many_arguments)]
pub async fn process_concentrated_amm_pool_liquidity_campaign(
    db: Arc<dyn Queryable>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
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
    enforce_data_source_ready(data_source, to, "Concentrated liquidity AMM", dex).await?;

    let (data, positions) = if let Some(activation_block) = activation_block {
        let (amm_pool, raw_positions) = try_join!(
            data_source.fetch_concentrated_pool_at_block(activation_block.number, pool_id),
            data_source.fetch_concentrated_positions_at_block(activation_block.number, pool_id)
        )
        .with_context(|| {
            format!(
                "Could not fetch AMM pool and initial campaign positions for pool with id {} at block {}",
                pool_id,
                activation_block.number
            )
        })?;

        let data = ConcentratedAmmPoolPositionWeightData {
            amm,
            amm_pool,
            invert_tokens,
            weight_target_token,
            resolved_token_prices: resolved_token_prices.clone(),
            price_range,
        };

        let mut positions = ConcentratedLiquidityAmmPoolPositions::default();

        for (_, position) in raw_positions.standalone.into_iter() {
            positions.insert_base_position(
                ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                    position.id.clone(),
                    position.owner,
                    campaign.from,
                    position.lower_tick,
                    position.upper_tick,
                    position.liquidity,
                    position.tokenized_vault_id,
                    &data,
                )?,
            );
        }

        for tokenized_vault in raw_positions.tokenized_vaults.into_values() {
            for position in tokenized_vault.underlying_positions_iter() {
                positions.insert_base_position(
                    ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                        position.id.clone(),
                        position.owner,
                        campaign.from,
                        position.lower_tick,
                        position.upper_tick,
                        position.liquidity,
                        position.tokenized_vault_id.clone(),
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

        positions.update_weights(None, campaign.from, &data)?;

        (data, positions)
    } else {
        let (amm_pool, positions) = db.get_campaign_concentrated_liquidity_amm_pool_and_positions(
            campaign.chain_type,
            campaign.chain_id,
            campaign.id,
        )
        .in_current_span()
        .await?
        .with_context(|| {
            format!(
                "No concentrated AMM pool and positions for campaign with id {} in chain with id {}",
                campaign.id, campaign.chain_id
            )
        })?;

        let data = ConcentratedAmmPoolPositionWeightData {
            amm,
            amm_pool,
            invert_tokens,
            weight_target_token,
            resolved_token_prices: resolved_token_prices.clone(),
            price_range,
        };

        (data, positions)
    };

    process_initialized_concentrated_amm_pool_liquidity_campaign(
        data_source,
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

#[allow(clippy::too_many_arguments)]
pub async fn process_initialized_concentrated_amm_pool_liquidity_campaign(
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    resolver_client: Arc<ResolverClient>,
    campaign: &Campaign,
    from: NaiveDateTime,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
    data: ConcentratedAmmPoolPositionWeightData,
    positions: ConcentratedLiquidityAmmPoolPositions,
) -> anyhow::Result<ProcessedCampaign> {
    let usd_tvl = resolver_client
        .resolve_amm_pool_with_tvl(
            campaign.chain_type,
                campaign.chain_id,
                pool_id
            )
            .await
            .with_context(|| format!(
                "Could not resolve AMM pool with TVL for address {} in chain with type {} and id {}",
                pool_id,
                campaign.chain_type,
                campaign.chain_id
            ))?
            .usd_tvl;

    let mut distributor =
        Distributor::from_concentrated_liquidity_amm_pool_positions(campaign, data, positions);

    let updates = data_source
        .fetch_concentrated_updates_in_range(pool_id, from, to)
        .in_current_span()
        .await?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp)?;

        let (positions, data) = distributor.positions_with_data_mut();

        match update.event {
            ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                position_id,
                owner,
                lower_tick,
                upper_tick,
                delta,
                tokenized_vault_id,
            } => {
                match positions.base_position_by_id(&position_id) {
                    Some(position) => {
                        position.update_weight(Some(delta), update.timestamp, data)?;
                    }
                    None => {
                        let resolved_delta: U256 = delta.try_into().with_context(|| {
                            format!("Negative removal for liquidity change event for owner {} at timestamp {}",
                                owner,
                                update.timestamp
                            )
                        })?;

                        positions.insert_base_position(
                            ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                                position_id,
                                owner,
                                update.timestamp,
                                lower_tick,
                                upper_tick,
                                resolved_delta,
                                tokenized_vault_id,
                                data,
                            )?,
                        );
                    }
                };
            }
            ConcentratedAmmPoolUpdateEvent::LiquidityTransfer { position_id, to } => {
                if let Some(position) = positions.base_position_by_id(&position_id) {
                    position.base.owner = to;
                }
            }
            ConcentratedAmmPoolUpdateEvent::SwapChange {
                tick,
                sqrt_price_x96,
            } => {
                data.amm_pool.tick = tick;
                data.amm_pool.sqrt_price_x96 = sqrt_price_x96;

                // The Some(I256::ZERO) is necessary to recalculate the actual weight for all positions,
                // instead of simply adjusting the minimum weight etc
                positions
                    .update_weights(Some(I256::ZERO), update.timestamp, data)
                    .context("Could not update weights for positions while pool state changed")?;
            }
            ConcentratedAmmPoolUpdateEvent::TokenizedVault(event) => match event {
                TokenizedVaultUpdateEvent::LiquidityChange {
                    vault_id,
                    owner,
                    delta,
                } => {
                    if let Some(tokenized_vault) = positions.tokenized_vault_by_id(&vault_id) {
                        if let Some(position) = tokenized_vault.vault_position_by_owner(&owner) {
                            let absolute_delta: U256 = delta.abs().try_into()?;
                            if delta.is_negative() {
                                position.shares = position
                                        .shares
                                        .checked_sub(absolute_delta)
                                        .with_context(|| {
                                            format!(
                                                "Tried to burn more than allowed on ALM position for owner {owner}"
                                            )
                                        })?;
                            } else {
                                position.shares += absolute_delta;
                            }
                        } else {
                            let resolved_delta: U256 = delta.try_into().with_context(|| {
                                format!("Negative delta for new ALM position for owner {owner}")
                            })?;

                            positions.insert_tokenized_vault_position(
                                owner,
                                update.timestamp,
                                None,
                                None,
                                resolved_delta,
                                vault_id,
                            )?;
                        }
                    }
                }
                TokenizedVaultUpdateEvent::LiquidityTransfer {
                    vault_id,
                    owner,
                    to,
                    amount,
                } => {
                    let amount: U256 = amount
                        .try_into()
                        .context("Could not convert I256 to U256")?;

                    if let Some(tokenized_vault) = positions.tokenized_vault_by_id(&vault_id) {
                        if let Some(position) = tokenized_vault.vault_position_by_owner(&owner) {
                            position.shares -= amount;
                        } else {
                            return Err(anyhow::anyhow!(
                                "No source position owned by {owner} while processing a liquidity transfer event"
                            ));
                        }

                        if let Some(position) = tokenized_vault.vault_position_by_owner(&to) {
                            position.shares += amount;
                        } else {
                            positions.insert_tokenized_vault_position(
                                to,
                                update.timestamp,
                                None,
                                None,
                                amount,
                                vault_id,
                            )?;
                        }
                    }
                }
            },
        }

        positions.update_weights(None, update.timestamp, data)?;
    }

    let finalized_bundle = distributor.finalize(to)?;

    Ok(ProcessedCampaign {
        concentrated_liquidity_amm_pool: Some(finalized_bundle.data.amm_pool),
        full_range_liquidity_amm_pool: None,
        base_positions: Positions::<(), BasePosition>::default(),
        concentrated_liquidity_amm_pool_positions: finalized_bundle.positions,
        full_range_liquidity_amm_pool_positions: Positions::<
            FullRangeAmmPoolPositionWeightData,
            FullRangeLiquidityAmmPoolPosition,
        >::default(),
        point_distributions: finalized_bundle.distributions,
        point_distribution_snapshots: finalized_bundle.distribution_snapshots,
        usd_tvl,
    })
}
