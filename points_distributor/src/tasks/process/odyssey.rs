use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::{Bytes, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{BlockNumberAndTimestamp, address::Address};
use metrom_data_sources::{
    humanize_u256, registry::DataSourcesRegistry, traits::odyssey::OdysseyDataSource,
};
use metrom_resolver_client::{ResolverClient, Token};

use crate::{
    db::Queryable,
    distributor::Distributor,
    tasks::process::enforce_data_source_ready,
    types::{
        campaign::{Campaign, OdysseyTarget, ProcessedCampaign},
        positions::{
            BasePosition, BasePositions, ConcentratedLiquidityAmmPoolPosition,
            FullRangeLiquidityAmmPoolPosition, Position, Positions,
            TokenizedVaultUnderlyingPosition,
        },
    },
    utils::{ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData},
};

const DURATION_30_MINUTES: Duration = Duration::from_secs(1800);
const MAX_STATE_ITERATIONS: usize = 48;

#[allow(clippy::too_many_arguments)]
pub async fn process_odyssey_campaign(
    db: Arc<dyn Queryable>,
    resolver_client: Arc<ResolverClient>,
    data_sources_registry: Arc<DataSourcesRegistry>,
    campaign: Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<BlockNumberAndTimestamp>,
    to: NaiveDateTime,
    target: &OdysseyTarget,
) -> anyhow::Result<ProcessedCampaign> {
    let data_source = data_sources_registry
        .try_get_odyssey(campaign.chain_type, campaign.chain_id, &target.brand)
        .with_context(|| format!("No Odyssey subgraph client for brand {}", target.brand))?;

    enforce_data_source_ready(data_source, to, "Odyssey", &target.brand).await?;

    let asset_usd_price = *resolved_token_prices.get(&target.asset).with_context(|| {
        format!(
            "Could not find resolved USD price for Odyssey asset {}",
            target.asset
        )
    })?;
    let resolved_asset = resolver_client
        .resolve_unpriced_token(campaign.chain_type, campaign.chain_id, target.asset)
        .await
        .with_context(|| {
            format!(
                "Could not resolve Odyssey asset at address {}",
                target.asset
            )
        })?;

    let positions = if let Some(activation_block) = activation_block {
        let (_, mut positions) = fetch_positions_and_usd_tvl(
            data_source,
            activation_block,
            campaign.from,
            &target,
            &resolved_asset,
            asset_usd_price,
        )
        .await
        .context("Could not fetch concentrated AMM pool liquidity positions and data")?;

        positions.update_weights(None, campaign.from, &())?;

        positions
    } else {
        let positions = db
            .get_campaign_base_positions(campaign.chain_type, campaign.chain_id, campaign.id)
            .await
            .with_context(|| {
                format!(
                    "No positions for campaign with id {} in chain with id {}",
                    campaign.id, campaign.chain_id
                )
            })?;

        positions
    };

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

    let mut distributor = Distributor::from_base_positions(campaign, positions, None, false);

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

        let (usd_tvl_new, new_positions) = match fetch_positions_and_usd_tvl(
            data_source,
            block,
            block.timestamp,
            &target,
            &resolved_asset,
            asset_usd_price,
        )
        .await
        {
            Ok(res) => res,
            Err(err) => {
                tracing::warn!(
                    "Could not fetch Odyssey positions and USD TVL at {new_updated_at}, ignoring further campaign processing: {err:?}"
                );
                break;
            }
        };

        let (positions, _) = distributor.positions_with_data_mut();

        merge_positions_snapshot(positions, new_positions, block.timestamp)?;

        distributor.distribute_points(new_updated_at)?;
        distributor.campaign().updated_at = Some(new_updated_at);
        usd_tvl = usd_tvl_new;

        if new_updated_at == to {
            break;
        }

        iterations += 1;
    }

    let finalized_bundle = distributor.finalize(new_updated_at)?;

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
        usd_tvl,
    })
}

#[allow(clippy::too_many_arguments)]
async fn fetch_positions_and_usd_tvl(
    data_source: &dyn OdysseyDataSource,
    block: BlockNumberAndTimestamp,
    last_accrued_at: NaiveDateTime,
    target: &OdysseyTarget,
    resolved_asset: &Token,
    asset_usd_price: f64,
) -> anyhow::Result<(f64, Positions<(), BasePosition>)> {
    let raw_positions = data_source
        .fetch_positions_at_block(block.number, target.strategy_id, target.asset)
        .await
        .with_context(|| {
            format!(
                "Could not fetch Odyssey positions at block {} for brand {} and asset {}",
                block.number, target.brand, target.asset
            )
        })?;

    let mut usd_tvl = 0.0;
    let mut positions = Positions::<(), BasePosition>::default();

    for position in raw_positions.standalone.into_values() {
        let weight = humanize_u256(position.virtual_weight(), resolved_asset.decimals as u8)?;
        let weight = weight * asset_usd_price;

        usd_tvl += weight;

        positions.insert_base_position(BasePosition {
            id: position.id,
            last_accrued_at,
            minimum_weight: weight,
            weight,
            owner: position.owner,
            tokenized_vault_id: position.tokenized_vault_id,
        });
    }

    for tokenized_vault in raw_positions.tokenized_vaults.into_values() {
        for position in tokenized_vault.underlying_positions_iter() {
            let weight = humanize_u256(position.virtual_weight(), resolved_asset.decimals as u8)?;
            let weight = weight * asset_usd_price;

            usd_tvl += weight;

            positions.insert_base_position(BasePosition {
                id: position.id.clone(),
                last_accrued_at,
                minimum_weight: weight,
                weight,
                owner: position.owner,
                tokenized_vault_id: position.tokenized_vault_id.clone(),
            });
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

    Ok((usd_tvl, positions))
}

pub fn merge_positions_snapshot(
    previous: &mut BasePositions,
    next: BasePositions,
    next_snapshot_timestamp: NaiveDateTime,
) -> anyhow::Result<()> {
    let next_ids: HashSet<Bytes> = next.standalone.keys().cloned().collect();
    for (id, new) in next.standalone {
        match previous.standalone.get_mut(&id) {
            Some(updated) => {
                updated.owner = new.owner;
                updated.update_weight(
                    Some(new.weight - updated.weight),
                    next_snapshot_timestamp,
                    &(),
                )?;
            }
            None => {
                previous.standalone.insert(id, new);
            }
        }
    }
    for (id, old) in &mut previous.standalone {
        if !next_ids.contains(id) {
            <BasePosition as Position<()>>::fully_reset(old);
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
                    updated.owner = new.owner;
                    updated.update_weight(
                        Some(new.weight - updated.weight),
                        next_snapshot_timestamp,
                        &{},
                    )?;
                }
                None => {
                    entry.underlying_positions.insert(id, new);
                }
            }
        }
        for (id, old) in entry.underlying_positions.iter_mut() {
            if !next_underlying.contains(id) {
                <BasePosition as Position<()>>::fully_reset(old);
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
                <BasePosition as Position<()>>::fully_reset(pos);
            }
            for (_, pos) in vault.positions.iter_mut() {
                pos.shares = U256::ZERO;
            }
        }
    }

    Ok(())
}
