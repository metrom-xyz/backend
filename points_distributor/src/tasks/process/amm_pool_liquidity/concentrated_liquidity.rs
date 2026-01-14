use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::{Bytes, I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{BlockNumberAndTimestamp, address::Address, amm_pool_id::AmmPoolId};
use metrom_data_sources::traits::{
    amm::concentrated_liquidity::{
        ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityProcessableAmmDataSource,
    },
    tokenized_vault::TokenizedVaultUpdateEvent,
};
use metrom_points_commons::SupportedAmm;
use metrom_resolver_client::ResolverClient;
use tokio::try_join;

use crate::{
    db::Queryable,
    distributor::Distributor,
    tasks::process::enforce_data_source_ready,
    types::{
        campaign::{Campaign, PriceRange, ProcessedCampaign},
        positions::{
            BasePosition, ConcentratedLiquidityAmmPoolPosition,
            ConcentratedLiquidityAmmPoolPositions, FullRangeLiquidityAmmPoolPosition, Position,
            Positions, TokenizedVaultUnderlyingPosition,
        },
    },
    utils::{ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData},
};

const DURATION_30_MINUTES: Duration = Duration::from_secs(1800);
const MAX_STATE_ITERATIONS: usize = 48;

#[allow(clippy::too_many_arguments)]
pub async fn process_concentrated_amm_pool_liquidity_campaign(
    db: Arc<dyn Queryable>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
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
    enforce_data_source_ready(data_source, to, "Concentrated liquidity AMM", dex).await?;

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

    let campaign_id = campaign.id;

    let (data, positions) = if let Some(activation_block) = activation_block {
        let (data, mut positions) = fetch_concentrated_amm_pool_liquidity_positions_and_data(
            data_source,
            activation_block,
            campaign.from,
            pool_id,
            resolved_token_prices.clone(),
            amm,
            invert_tokens,
            weight_target_token,
            price_range.clone(),
        )
        .await
        .context("Could not fetch concentrated AMM pool liquidity positions and data")?;

        positions.update_weights(None, campaign.from, &data)?;

        (data, positions)
    } else {
        let (amm_pool, positions) = db.get_campaign_concentrated_liquidity_amm_pool_and_positions(
            campaign.chain_type,
            campaign.chain_id,
            campaign.id,
        )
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
            price_range: price_range.clone(),
        };

        (data, positions)
    };

    if data_source.supports_fetch_concentrated_updates_in_range() {
        process_events_campaign(
            data_source,
            campaign,
            from,
            to,
            usd_tvl,
            pool_id,
            data,
            positions,
        )
        .await
        .with_context(|| format!("Could not process events campaign with id {campaign_id}"))
    } else {
        process_no_events_campaign(
            data_source,
            resolver_client.clone(),
            campaign,
            resolved_token_prices,
            to,
            pool_id,
            data,
            positions,
            usd_tvl,
            amm,
            invert_tokens,
            weight_target_token,
            price_range,
        )
        .await
        .with_context(|| format!("Could not process no events campaign with id {campaign_id}"))
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn process_events_campaign(
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    campaign: Campaign,
    from: NaiveDateTime,
    to: NaiveDateTime,
    usd_tvl: f64,
    pool_id: AmmPoolId,
    data: ConcentratedAmmPoolPositionWeightData,
    positions: ConcentratedLiquidityAmmPoolPositions,
) -> anyhow::Result<ProcessedCampaign> {
    let mut distributor =
        Distributor::from_concentrated_liquidity_amm_pool_positions(campaign, data, positions);

    let updates = data_source
        .fetch_concentrated_updates_in_range(pool_id, from, to)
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
                                                "Tried to burn more than allowed on tokenized vault position for owner {owner}"
                                            )
                                        })?;
                            } else {
                                position.shares += absolute_delta;
                            }
                        } else {
                            let resolved_delta: U256 = delta.try_into().with_context(|| {
                                format!("Negative delta for new tokenized vault position for owner {owner}")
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
        campaign: finalized_bundle.campaign,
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

#[allow(clippy::too_many_arguments)]
async fn process_no_events_campaign(
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    resolver_client: Arc<ResolverClient>,
    campaign: Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
    data: ConcentratedAmmPoolPositionWeightData,
    positions: ConcentratedLiquidityAmmPoolPositions,
    usd_tvl: f64,
    amm: SupportedAmm,
    invert_tokens: bool,
    weight_target_token: Option<Address>,
    price_range: Option<PriceRange>,
) -> anyhow::Result<ProcessedCampaign> {
    // Here we use a mechanism to avoid temporary data source interruprions to mess up the campaign's distributions.
    // With realtime events we don't have this issue, because as soon as the data source comes back, we can simply
    // fetch the events that happened "meanwhile" and replay the pool's history, not losing anything.
    // If we can't use events though, and we just fetch spot positions, and the data source goes away for any period of
    // time, we would lose that period of time. As such, we need to have a sort of maximum time cutoff to subdivide this
    // lost time and fetch positions state there, "in between".

    let campaign_chain_type = campaign.chain_type;
    let campaign_chain_id = campaign.chain_id;
    let campaign_id = campaign.id;
    let mut new_updated_at = campaign.updated_at.with_context(|| {
        format!(
            "No updated at for campaign with id {} in chain with id {}",
            campaign_id, campaign_chain_id
        )
    })?;

    let mut distributor =
        Distributor::from_concentrated_liquidity_amm_pool_positions(campaign, data, positions);

    let mut iterations = 0usize;
    while iterations < MAX_STATE_ITERATIONS {
        new_updated_at = (new_updated_at + DURATION_30_MINUTES).min(to);

        tracing::info!(
            "Distributing points on campaign with id {campaign_id} in chain with id {campaign_chain_id} based on state fetched at {new_updated_at} ({iterations} iteration(s))"
        );

        let block = resolver_client
            .resolve_block_at(campaign_chain_type, campaign_chain_id, new_updated_at)
            .await
            .with_context(|| format!("Could not resolve block at timestamp {new_updated_at}"))?;

        let (data, new_positions) = match fetch_concentrated_amm_pool_liquidity_positions_and_data(
            data_source,
            block,
            block.timestamp,
            pool_id,
            resolved_token_prices.clone(),
            amm,
            invert_tokens,
            weight_target_token,
            price_range.clone(),
        )
        .await
        {
            Ok(res) => res,
            Err(err) => {
                tracing::warn!(
                    "Could not fetch concentrated AMM pool liquidity positions and data at {new_updated_at}, ignoring further campaign processing: {err:?}"
                );
                break;
            }
        };

        let (positions, _) = distributor.positions_with_data_mut();

        merge_positions_snapshot(positions, new_positions, &data, block.timestamp)?;

        distributor.set_data(data);
        distributor.distribute_points(new_updated_at)?;
        distributor.campaign().updated_at = Some(new_updated_at);

        if new_updated_at == to {
            break;
        }

        iterations += 1;
    }

    let finalized_bundle = distributor.finalize(new_updated_at)?;

    Ok(ProcessedCampaign {
        campaign: finalized_bundle.campaign,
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

#[allow(clippy::too_many_arguments)]
async fn fetch_concentrated_amm_pool_liquidity_positions_and_data(
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    block: BlockNumberAndTimestamp,
    last_accrued_at: NaiveDateTime,
    pool_id: AmmPoolId,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    amm: SupportedAmm,
    invert_tokens: bool,
    weight_target_token: Option<Address>,
    price_range: Option<PriceRange>,
) -> anyhow::Result<(
    ConcentratedAmmPoolPositionWeightData,
    Positions<ConcentratedAmmPoolPositionWeightData, ConcentratedLiquidityAmmPoolPosition>,
)> {
    let (amm_pool, raw_positions) = try_join!(
        data_source.fetch_concentrated_pool_at_block(block.number, pool_id),
        data_source.fetch_concentrated_positions_at_block(block.number, pool_id)
    )?;

    let data = ConcentratedAmmPoolPositionWeightData {
        amm,
        amm_pool,
        resolved_token_prices: resolved_token_prices.clone(),
        invert_tokens,
        weight_target_token,
        price_range,
    };

    let mut positions = Positions::<
        ConcentratedAmmPoolPositionWeightData,
        ConcentratedLiquidityAmmPoolPosition,
    >::default();

    for (_, position) in raw_positions.standalone.into_iter() {
        positions.insert_base_position(
            ConcentratedLiquidityAmmPoolPosition::new_without_usd_value(
                position.id,
                position.owner,
                last_accrued_at,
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
                    last_accrued_at,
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
                last_accrued_at,
                None,
                None,
                position.shares,
                position.vault_id.clone(),
            )?;
        }
    }

    Ok((data, positions))
}

pub fn merge_positions_snapshot(
    previous: &mut ConcentratedLiquidityAmmPoolPositions,
    next: ConcentratedLiquidityAmmPoolPositions,
    data: &ConcentratedAmmPoolPositionWeightData,
    next_snapshot_timestamp: NaiveDateTime,
) -> anyhow::Result<()> {
    let next_ids: HashSet<Bytes> = next.standalone.keys().cloned().collect();
    for (id, new) in next.standalone {
        match previous.standalone.get_mut(&id) {
            Some(updated) => {
                updated.base.owner = new.base.owner;

                let new_liquidity_signed: I256 = new.liquidity.try_into()?;
                let old_liquidity_signed: I256 = updated.liquidity.try_into()?;
                let delta = new_liquidity_signed - old_liquidity_signed;
                updated.update_weight(Some(delta), next_snapshot_timestamp, data)?;
            }
            None => {
                previous.standalone.insert(id, new);
            }
        }
    }
    for (id, old) in &mut previous.standalone {
        if !next_ids.contains(id) {
            old.fully_reset();
        }
    }

    let next_vaults: HashSet<Bytes> = next.tokenized_vaults.keys().cloned().collect();
    for (vault_id, new_vault) in next.tokenized_vaults {
        let entry = previous.tokenized_vaults.entry(vault_id).or_default();

        let next_underlying: HashSet<Bytes> =
            new_vault.underlying_positions.keys().cloned().collect();
        for (id, new) in new_vault.underlying_positions {
            match entry.underlying_positions.get_mut(&id) {
                Some(updated) => {
                    updated.base.owner = new.base.owner;

                    let new_liquidity_signed: I256 = new.liquidity.try_into()?;
                    let old_liquidity_signed: I256 = updated.liquidity.try_into()?;
                    let delta = new_liquidity_signed - old_liquidity_signed;
                    updated.update_weight(Some(delta), next_snapshot_timestamp, data)?;
                }
                None => {
                    entry.underlying_positions.insert(id, new);
                }
            }
        }
        for (id, old) in entry.underlying_positions.iter_mut() {
            if !next_underlying.contains(id) {
                old.fully_reset();
            }
        }

        let next_positions: HashSet<Address> = new_vault.positions.keys().cloned().collect();
        for (owner, new) in new_vault.positions {
            match entry.positions.get_mut(&owner) {
                Some(old) => old.shares = new.shares,
                None => {
                    entry.positions.insert(owner, new);
                }
            }
        }
        for (owner, old) in entry.positions.iter_mut() {
            if !next_positions.contains(owner) {
                old.shares = U256::ZERO;
            }
        }
    }

    for (vault_id, vault) in previous.tokenized_vaults.iter_mut() {
        if !next_vaults.contains(vault_id) {
            for (_, pos) in vault.underlying_positions.iter_mut() {
                pos.fully_reset();
            }
            for (_, pos) in vault.positions.iter_mut() {
                pos.shares = U256::ZERO;
            }
        }
    }

    Ok(())
}
