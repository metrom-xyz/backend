use std::sync::Arc;

use alloy::primitives::{Bytes, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{BlockNumberAndTimestamp, chain_type::ChainType};
use metrom_data_sources::{
    humanize_i256, humanize_u256,
    registry::DataSourcesRegistry,
    traits::{BaseUpdateEvent, alm::TokenizedVaultUpdateEvent},
};
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::Queryable,
    distributor::Distributor,
    tasks::process::enforce_data_source_ready,
    types::{
        campaign::{Campaign, ProcessedCampaign},
        positions::{
            BasePosition, ConcentratedLiquidityAmmPoolPositions,
            FullRangeLiquidityAmmPoolPositions, Positions, TokenizedVaultUnderlyingPosition,
        },
    },
};

#[allow(clippy::too_many_arguments)]
pub async fn process_gmx_v1_liquidity_campaign(
    db: Arc<dyn Queryable>,
    chain_type: ChainType,
    chain_id: i32,
    resolver: Arc<ResolverClient>,
    data_sources_registry: Arc<DataSourcesRegistry>,
    campaign: &Campaign,
    activation_block: Option<BlockNumberAndTimestamp>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    brand: &String,
) -> anyhow::Result<ProcessedCampaign> {
    let data_source = data_sources_registry
        .try_get_gmx_v1(chain_type, chain_id, brand)
        .with_context(|| format!("No GMX v1 subgraph client for brand {brand}"))?;

    enforce_data_source_ready(data_source, to, "GMX v1", brand).await?;

    let usd_tvl = resolver
        .resolve_all_gmx_v1_collaterals_in_chain_for_brand(
            chain_type,
            chain_id,
            campaign.brand.clone(),
        )
        .await
        .with_context(|| {
            format!(
                "Could not resolve GMX v1 collaterals for brand {}",
                campaign.brand
            )
        })?
        .into_values()
        .fold(0.0, |acc, collateral| acc + collateral.usd_tvl);

    let mut positions = if let Some(activation_block) = activation_block {
        let raw_positions = data_source
            .fetch_positions_at_block(activation_block.number)
            .in_current_span()
            .await?;

        let mut positions = Positions::<(), BasePosition>::default();

        for (_, position) in raw_positions.standalone.into_iter() {
            let weight = humanize_u256(position.virtual_weight(), 18)?;

            positions.insert_base_position(BasePosition {
                id: position.id,
                last_accrued_at: campaign.from,
                minimum_weight: weight,
                weight,
                owner: position.owner,
                tokenized_vault_id: position.tokenized_vault_id,
            });
        }

        for tokenized_vault in raw_positions.tokenized_vaults.into_values() {
            for position in tokenized_vault.underlying_positions_iter() {
                let weight = humanize_u256(position.virtual_weight(), 18)?;

                positions.insert_base_position(BasePosition {
                    id: position.id.clone(),
                    last_accrued_at: campaign.from,
                    minimum_weight: weight,
                    weight,
                    owner: position.owner,
                    tokenized_vault_id: position.tokenized_vault_id.clone(),
                });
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

        positions
    } else {
        db.get_campaign_base_positions(campaign.chain_type, campaign.chain_id, campaign.id)
            .in_current_span()
            .await?
    };

    positions.update_weights(None, campaign.from, &())?;

    let mut distributor = Distributor::from_base_positions(campaign, positions, None, false);

    let updates = data_source
        .fetch_updates_in_range(from, to)
        .in_current_span()
        .await?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp)?;

        let (positions, _) = distributor.positions_with_data_mut();

        match update.event {
            BaseUpdateEvent::LiquidityChange {
                position_id,
                owner,
                delta,
                tokenized_vault_id,
            } => {
                match positions.base_position_by_id(&position_id) {
                    Some(position) => {
                        position.update_weight(
                            Some(humanize_i256(delta, 18)?),
                            update.timestamp,
                            &(),
                        )?;
                    }
                    None => {
                        let resolved_delta: U256 = delta.try_into().with_context(|| {
                            format!("Negative removal for liquidity change event for owner {} at timestamp {}",
                                owner,
                                update.timestamp
                            )
                        })?;
                        let resolved_delta = humanize_u256(resolved_delta, 18)?;

                        positions.insert_base_position(BasePosition {
                            id: position_id,
                            last_accrued_at: campaign.from,
                            minimum_weight: resolved_delta,
                            weight: resolved_delta,
                            owner,
                            tokenized_vault_id,
                        });
                    }
                };
            }
            BaseUpdateEvent::LiquidityTransfer { from, to, amount } => {
                let from_bytes: Bytes = from.into();
                if let Some(position) = positions.base_position_by_id(&from_bytes) {
                    let amount = humanize_u256(amount, 18)?;

                    position.weight -= amount;

                    let tokenized_vault_id = position.tokenized_vault_id.clone();

                    let to_bytes: Bytes = to.into();
                    match positions.base_position_by_id(&to_bytes) {
                        None => {
                            positions.insert_base_position(BasePosition {
                                id: to_bytes,
                                last_accrued_at: campaign.from,
                                minimum_weight: amount,
                                weight: amount,
                                owner: to,
                                tokenized_vault_id,
                            });
                        }
                        Some(position) => {
                            position.weight += amount;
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
        full_range_liquidity_amm_pool: None,
        base_positions: finalized_bundle.positions,
        concentrated_liquidity_amm_pool_positions: ConcentratedLiquidityAmmPoolPositions::default(),
        full_range_liquidity_amm_pool_positions: FullRangeLiquidityAmmPoolPositions::default(),
        point_distributions: finalized_bundle.distributions,
        point_distribution_snapshots: finalized_bundle.distribution_snapshots,
        usd_tvl,
    })
}
