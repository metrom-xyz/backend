use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::{Bytes, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{BlockNumberAndTimestamp, address::Address, amm_pool_id::AmmPoolId};
use metrom_data_sources::traits::{
    BaseUpdateEvent, amm::full_range_liquidity::FullRangeLiquidityProcessableAmmDataSource,
    tokenized_vault::TokenizedVaultUpdateEvent,
};
use metrom_resolver_client::ResolverClient;
use tokio::try_join;

use crate::{
    db::Queryable,
    distributor::Distributor,
    tasks::process::enforce_data_source_ready,
    types::{
        campaign::{Campaign, ProcessedCampaign},
        positions::{
            BasePosition, ConcentratedLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPosition,
            FullRangeLiquidityAmmPoolPositions, Position, Positions,
        },
    },
    utils::{
        ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData,
        full_range_amm_pool_position_weight,
    },
};

const DURATION_30_MINUTES: Duration = Duration::from_secs(1800);
const MAX_STATE_ITERATIONS: usize = 48;

#[allow(clippy::too_many_arguments)]
pub async fn process_full_range_amm_pool_liquidity_campaign(
    db: Arc<dyn Queryable>,
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    campaign: Campaign,
    resolver_client: Arc<ResolverClient>,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<BlockNumberAndTimestamp>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    dex: &String,
    pool_id: AmmPoolId,
    weight_target_token: Option<Address>,
) -> anyhow::Result<ProcessedCampaign> {
    enforce_data_source_ready(data_source, to, "Full range liquidity AMM", dex).await?;

    let campaign_id = campaign.id;

    let (data, positions) = if let Some(activation_block) = activation_block {
        let (data, mut positions) = fetch_full_range_amm_pool_liquidity_positions_and_data(
            data_source,
            activation_block,
            campaign.from,
            pool_id,
            resolved_token_prices.clone(),
            weight_target_token,
        )
        .await
        .context("Could not fetch full range AMM pool liquidity positions and data")?;

        positions.update_weights(None, campaign.from, &data)?;

        (data, positions)
    } else {
        let (amm_pool, positions) = db.get_campaign_full_range_liquidity_amm_pool_and_positions(
            campaign.chain_type,
            campaign.chain_id,
            campaign.id
        )
            .await?
            .with_context(|| format!(
                "No full range AMM pool and positions for campaign with id {} in chain with id {}",
                campaign.id,
                campaign.chain_id
            ))?;

        let data = FullRangeAmmPoolPositionWeightData {
            amm_pool,
            resolved_token_prices: resolved_token_prices.clone(),
            weight_target_token,
        };

        (data, positions)
    };

    if data_source.supports_fetch_full_range_updates_in_range() {
        process_events_campaign(data_source, campaign, from, to, pool_id, data, positions)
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
            weight_target_token,
            data,
            positions,
        )
        .await
        .with_context(|| format!("Could not process no events campaign with id {campaign_id}"))
    }
}

#[allow(clippy::too_many_arguments)]
async fn process_events_campaign(
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    campaign: Campaign,
    from: NaiveDateTime,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
    data: FullRangeAmmPoolPositionWeightData,
    positions: FullRangeLiquidityAmmPoolPositions,
) -> anyhow::Result<ProcessedCampaign> {
    let mut usd_tvl = 0.0;
    for token in &data.amm_pool.tokens {
        let usd_price = data.resolved_token_prices.get(&token.address).with_context(|| format!(
            "Could not find priced token for address {} while calculating full range AMM pool USD TVL",
            token.address
        ))?;
        usd_tvl += token.tvl * usd_price;
    }

    let campaign_from = campaign.from;
    let mut distributor =
        Distributor::from_full_range_liquidity_amm_pool_positions(campaign, data, positions);

    let updates = data_source
        .fetch_full_range_updates_in_range(pool_id, from, to)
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
                                    format!("Negative delta for new tokenized vault position for owner {owner}")
                                })?;

                            tokenized_vault.insert_vault_position(
                                owner,
                                campaign_from,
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
                                campaign_from,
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
        campaign: finalized_bundle.campaign,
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

#[allow(clippy::too_many_arguments)]
async fn process_no_events_campaign(
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    resolver_client: Arc<ResolverClient>,
    campaign: Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    to: NaiveDateTime,
    pool_id: AmmPoolId,
    weight_target_token: Option<Address>,
    data: FullRangeAmmPoolPositionWeightData,
    positions: FullRangeLiquidityAmmPoolPositions,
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
        Distributor::from_full_range_liquidity_amm_pool_positions(campaign, data, positions);

    let mut usd_tvl = 0.0;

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

        let (data, new_positions) = match fetch_full_range_amm_pool_liquidity_positions_and_data(
            data_source,
            block,
            block.timestamp,
            pool_id,
            resolved_token_prices.clone(),
            weight_target_token,
        )
        .await
        {
            Ok(res) => res,
            Err(err) => {
                tracing::warn!(
                    "Could not fetch full range AMM pool liquidity positions and data at {new_updated_at}, ignoring further campaign processing: {err:?}"
                );
                break;
            }
        };

        usd_tvl = 0.0;
        for token in &data.amm_pool.tokens {
            let usd_price = data.resolved_token_prices.get(&token.address).with_context(|| format!(
            "Could not find priced token for address {} while calculating full range AMM pool USD TVL",
            token.address
        ))?;
            usd_tvl += token.tvl * usd_price;
        }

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

async fn fetch_full_range_amm_pool_liquidity_positions_and_data(
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    block: BlockNumberAndTimestamp,
    last_accrued_at: NaiveDateTime,
    pool_id: AmmPoolId,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    weight_target_token: Option<Address>,
) -> anyhow::Result<(
    FullRangeAmmPoolPositionWeightData,
    Positions<FullRangeAmmPoolPositionWeightData, FullRangeLiquidityAmmPoolPosition>,
)> {
    let (amm_pool, raw_positions) = try_join!(
        data_source.fetch_full_range_pool_at_block(block.number, pool_id),
        data_source.fetch_full_range_positions_at_block(block.number, pool_id)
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
        positions.insert_base_position(FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
            position.owner,
            last_accrued_at,
            position.virtual_weight(),
            position.tokenized_vault_id,
            &data,
        )?);
    }

    for tokenized_vault in raw_positions.tokenized_vaults.into_values() {
        for position in tokenized_vault.underlying_positions_iter() {
            positions.insert_base_position(
                FullRangeLiquidityAmmPoolPosition::new_without_usd_value(
                    position.owner,
                    last_accrued_at,
                    position.virtual_weight(),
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
    previous: &mut FullRangeLiquidityAmmPoolPositions,
    next: FullRangeLiquidityAmmPoolPositions,
    data: &FullRangeAmmPoolPositionWeightData,
    next_snapshot_timestamp: NaiveDateTime,
) -> anyhow::Result<()> {
    let next_ids: HashSet<Bytes> = next.standalone.keys().cloned().collect();
    for (id, new) in next.standalone {
        match previous.standalone.get_mut(&id) {
            Some(updated) => {
                updated.base.owner = new.base.owner;
                updated.liquidity = new.liquidity;

                let previous_weight = updated.base.weight;

                updated.base.weight = full_range_amm_pool_position_weight(updated, data)?;

                if previous_weight == 0.0 && updated.base.weight > 0.0 {
                    // the position is now ready to accrue points
                    // again, let's reset every counter
                    updated.base.minimum_weight = updated.base.weight;
                    updated.base.last_accrued_at = next_snapshot_timestamp;
                } else if updated.base.weight < updated.base.minimum_weight {
                    updated.base.minimum_weight = updated.base.weight;
                }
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
                    updated.liquidity = new.liquidity;

                    let previous_weight = updated.base.weight;

                    updated.base.weight = full_range_amm_pool_position_weight(updated, data)?;

                    if previous_weight == 0.0 && updated.base.weight > 0.0 {
                        // the position is now ready to accrue points
                        // again, let's reset every counter
                        updated.base.minimum_weight = updated.base.weight;
                        updated.base.last_accrued_at = next_snapshot_timestamp;
                    } else if updated.base.weight < updated.base.minimum_weight {
                        updated.base.minimum_weight = updated.base.weight;
                    }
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
                Some(old) => {
                    old.base.owner = new.base.owner;
                    old.shares = new.shares;
                }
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
