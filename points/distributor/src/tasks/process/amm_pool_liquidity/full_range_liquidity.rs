use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Bytes, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{BlockNumberAndTimestamp, address::Address, amm_pool_id::AmmPoolId};
use metrom_data_sources::traits::{
    BaseUpdateEvent, alm::TokenizedVaultUpdateEvent,
    amm::full_range_liquidity::FullRangeLiquidityProcessableAmmDataSource,
};
use metrom_resolver_client::ResolverClient;
use tokio::try_join;
use tracing::Instrument;

use crate::{
    db::Queryable,
    distributor::Distributor,
    tasks::process::enforce_data_source_ready,
    types::{
        campaign::{Campaign, ProcessedCampaign},
        positions::{
            BasePosition, ConcentratedLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPosition,
            FullRangeLiquidityAmmPoolPositions, Positions,
        },
    },
    utils::{
        ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData,
        full_range_amm_pool_position_weight,
    },
};

#[allow(clippy::too_many_arguments)]
pub async fn process_full_range_amm_pool_liquidity_campaign(
    db: Arc<dyn Queryable>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    campaign: &Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<BlockNumberAndTimestamp>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    dex: &String,
    pool_id: AmmPoolId,
    weight_target_token: Option<Address>,
) -> anyhow::Result<ProcessedCampaign> {
    enforce_data_source_ready(data_source, to, "Full range liquidity AMM", dex).await?;

    let (data, positions) = if let Some(activation_block) = activation_block {
        let (amm_pool, raw_positions) = try_join!(
            data_source.fetch_full_range_pool_at_block(activation_block.number, pool_id),
            data_source.fetch_full_range_positions_at_block(activation_block.number, pool_id)
        )?;

        let data = FullRangeAmmPoolPositionWeightData {
            amm_pool,
            resolved_token_prices: resolved_token_prices.clone(),
            weight_target_token,
        };

        let mut positions = Positions::<
            FullRangeAmmPoolPositionWeightData,
            FullRangeLiquidityAmmPoolPosition,
        >::default();

        for (_, position) in raw_positions.standalone.into_iter() {
            positions.insert_base_position(
                FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                    position.owner,
                    campaign.from,
                    position.virtual_weight(),
                    position.tokenized_vault_id,
                    &data,
                )?,
            );
        }

        for tokenized_vault in raw_positions.tokenized_vaults.into_values() {
            for position in tokenized_vault.underlying_positions_iter() {
                positions.insert_base_position(
                    FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                        position.owner,
                        campaign.from,
                        position.virtual_weight(),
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

        positions.update_weights(campaign.from, &data)?;

        (data, positions)
    } else {
        let (amm_pool, positions) = db.get_campaign_full_range_liquidity_amm_pool_and_positions(campaign.chain_type, campaign.chain_id, campaign.id).in_current_span()
            .await?.with_context(|| format!("No full range AMM pool and positions for campaign with id {} in chain with id {}", campaign.id, campaign.chain_id))?;

        let data = FullRangeAmmPoolPositionWeightData {
            amm_pool,
            resolved_token_prices: resolved_token_prices.clone(),
            weight_target_token,
        };

        (data, positions)
    };

    process_initialized_full_range_amm_pool_liquidity_campaign(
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
pub async fn process_initialized_full_range_amm_pool_liquidity_campaign(
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    resolver_client: Arc<ResolverClient>,
    campaign: &Campaign,
    from: NaiveDateTime,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
    data: FullRangeAmmPoolPositionWeightData,
    positions: FullRangeLiquidityAmmPoolPositions,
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
        Distributor::from_full_range_liquidity_amm_pool_positions(campaign, data, positions);

    let updates = data_source
        .fetch_full_range_updates_in_range(pool_id, from, to)
        .in_current_span()
        .await?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp)?;

        let (positions, data) = distributor.positions_with_data_mut();

        match update.event {
            BaseUpdateEvent::LiquidityChange {
                position_id,
                owner,
                delta,
                tokenized_vault_id,
            } => {
                match positions.base_position_by_id(&position_id) {
                    Some(position) => {
                        let previous_weight = position.base.weight;

                        let absolute_delta: U256 = delta
                            .abs()
                            .try_into()
                            .with_context(|| format!("Invalid delta {delta}"))?;

                        if delta.is_negative() {
                            position.liquidity =
                                position.liquidity.checked_sub(absolute_delta).with_context(|| format!(
                                    "Removed more than allowed on position owned by {} (has {}, removed {})",
                                    owner,
                                    position.liquidity,
                                    absolute_delta
                                ))?;
                        } else {
                            position.liquidity += absolute_delta;
                        }

                        position.base.weight = full_range_amm_pool_position_weight(position, data)?;

                        if previous_weight == 0.0 && position.base.weight > 0.0 {
                            // the position is now ready to accrue points
                            // again, let's reset every counter
                            position.base.minimum_weight = position.base.weight;
                            position.base.last_accrued_at = update.timestamp;
                        } else if position.base.weight < position.base.minimum_weight {
                            position.base.minimum_weight = position.base.weight;
                        }
                    }
                    None => {
                        let resolved_delta: U256 = delta.try_into().with_context(|| {
                            format!("Negative removal for liquidity change event for owner {} at timestamp {}",
                                owner,
                                update.timestamp
                            )
                        })?;

                        positions.insert_base_position(
                            FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                                owner,
                                update.timestamp,
                                resolved_delta,
                                tokenized_vault_id,
                                data,
                            )?,
                        );
                    }
                };
            }
            BaseUpdateEvent::LiquidityTransfer { from, to, amount } => {
                let from_bytes: Bytes = from.into();
                if let Some(position) = positions.base_position_by_id(&from_bytes) {
                    position.liquidity -= amount;

                    let tokenized_vault_id = position.base.tokenized_vault_id.clone();

                    let to_bytes: Bytes = to.into();
                    match positions.base_position_by_id(&to_bytes) {
                        None => {
                            positions.insert_base_position(
                                FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                                    to,
                                    update.timestamp,
                                    amount,
                                    tokenized_vault_id,
                                    data,
                                )?,
                            );
                        }
                        Some(position) => {
                            position.liquidity += amount;
                        }
                    }
                }
            }
            BaseUpdateEvent::TokenizedVault(event) => match event {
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
                                            "Tried to burn more than allowed on tokenized vault position for owner {owner}"
                                        )
                                    })?;
                            } else {
                                position.shares += absolute_delta;
                            }
                        } else {
                            let resolved_delta: U256 = delta.try_into().with_context(|| {
                                format!("Negative delta for new ALM position for owner {owner}")
                            })?;

                            tokenized_vault.insert_vault_position(
                                owner,
                                campaign.from,
                                None,
                                None,
                                resolved_delta,
                                vault_id,
                            );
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
                            tokenized_vault.insert_vault_position(
                                owner,
                                campaign.from,
                                None,
                                None,
                                amount,
                                vault_id,
                            );
                        }
                    }
                }
            },
        }
    }

    let finalized_bundle = distributor.finalize(to)?;

    Ok(ProcessedCampaign {
        concentrated_liquidity_amm_pool: None,
        full_range_liquidity_amm_pool: Some(finalized_bundle.data.amm_pool),
        base_positions: Positions::<(), BasePosition>::default(),
        concentrated_liquidity_amm_pool_positions: Positions::<
            ConcentratedAmmPoolPositionWeightData,
            ConcentratedLiquidityAmmPoolPosition,
        >::default(),
        full_range_liquidity_amm_pool_positions: finalized_bundle.positions,
        point_distributions: finalized_bundle.distributions,
        point_distribution_snapshots: finalized_bundle.distribution_snapshots,
        usd_tvl,
    })
}
