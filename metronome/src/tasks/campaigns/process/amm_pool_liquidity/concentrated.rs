use std::sync::Arc;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::{U256_PPM_TO_WAD_MULTIPLIER, U256_WAD},
    types::{
        address::Address,
        campaign_target::AmmPoolLiquidityTarget,
        chain_type::ChainType,
        positions::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions},
    },
};
use metrom_data_sources::traits::{
    Update,
    alm::TokenizedVaultUpdateEvent,
    amm::concentrated_liquidity::{
        ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityProcessableAmmDataSource,
    },
};

use crate::{
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, distributor::Distributor, enforce_data_source_ready,
        process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, DistributionPeriod,
        ProcessCampaignContext, ProcessedBundle, UpdatesProcessor,
    },
    utils::{checked_div, checked_mul, checked_mul_div},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::process_kpi;

impl DistributablePosition<AmmPoolLiquidityTarget, 3> for ConcentratedAmmPoolLiquidityPosition {
    fn weights(
        &self,
        campaign: &Campaign,
        target: &AmmPoolLiquidityTarget,
        partition_weights: [U256; 3],
    ) -> anyhow::Result<[U256; 3]> {
        let current_pool_tick = target
            .tick
            .context("Missing tick state on concentrated AMM pool target")?;

        if self.lower_tick > current_pool_tick || self.upper_tick < current_pool_tick {
            return Ok([U256::ZERO; 3]);
        }

        let current_pool_sqrt_price_x96 = target
            .sqrt_price_x96
            .context("Missing sqrt price x96 state on concentrated AMM pool target")?;

        let mut weights = [U256::ZERO; 3];

        let (token0_balance, token1_balance) = self
            .token_tvls(target.amm, current_pool_tick, current_pool_sqrt_price_x96)?
            .unwrap_or((U256::ZERO, U256::ZERO));

        // token0 balance
        if !partition_weights[0].is_zero() {
            weights[0] = token0_balance;
        }

        // token1 balance
        if !partition_weights[1].is_zero() {
            weights[1] = token1_balance;
        }

        // liquidity
        if !partition_weights[2].is_zero() {
            let price_range_liquidity_multiplier = if let Some(price_range) = campaign
                .specification
                .as_ref()
                .and_then(|specification| specification.price_range.as_ref())
            {
                let lower_bound = price_range.from.max(self.lower_tick);
                let upper_bound = price_range.to.min(self.upper_tick);

                if self.lower_tick >= price_range.from && self.upper_tick <= price_range.to {
                    // the position is fully in the incentivized range, return its full weight
                    U256_WAD
                } else if self.upper_tick <= price_range.from
                    || self.lower_tick >= price_range.to
                    || lower_bound > upper_bound
                {
                    // the position is completely outside the incentivized range, nullify it
                    U256::ZERO
                } else {
                    // the position is only partially in the incentivized range, its weight multiplier will have
                    // to be < 1, and its weight reduced
                    let intersecting_range: U256 =
                        (upper_bound - lower_bound)
                        .try_into()
                        .with_context(|| format!("Could not compute intersecting tick range ({lower_bound} -> {upper_bound})"))?;

                    let full_range: U256 = (self.upper_tick - self.lower_tick)
                        .try_into()
                        .with_context(|| {
                            format!(
                                "Could not compute full tick range ({} -> {})",
                                self.lower_tick, self.upper_tick
                            )
                        })?;

                    checked_mul_div(intersecting_range, U256_WAD, full_range).context(
                        "Could not calculate intersecting range percentage over the full range",
                    )?
                }
            } else {
                U256_WAD
            };

            let numerator = checked_mul([self.liquidity, price_range_liquidity_multiplier])
                .context("Could not multiply liquidity by multiplier")?;

            weights[2] =
                checked_div(numerator, U256_WAD).context("Could not calculate liquidity weight")?;
        }

        Ok(weights)
    }
}

impl
    UpdatesProcessor<
        AmmPoolLiquidityTarget,
        3,
        ConcentratedAmmPoolLiquidityPosition,
        ConcentratedAmmPoolUpdateEvent,
    > for Distributor<AmmPoolLiquidityTarget, 3, ConcentratedAmmPoolLiquidityPosition>
{
    fn process(&mut self, update: Update<ConcentratedAmmPoolUpdateEvent>) -> anyhow::Result<()> {
        self.distribute(update.timestamp)?;

        let positions = self.positions();

        match update.event {
            ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                position_id,
                owner,
                lower_tick,
                upper_tick,
                delta,
                tokenized_vault_id,
            } => match positions.base_position_by_id(&position_id) {
                Some(position) => {
                    let absolute_delta: U256 = delta.abs().try_into()?;
                    if delta.is_negative() {
                        position.liquidity = position
                            .liquidity
                            .checked_sub(absolute_delta)
                            .with_context(|| {
                                format!(
                                    "Tried to burn more than allowed on position with id {}",
                                    position.id
                                )
                            })?;
                    } else {
                        position.liquidity += absolute_delta;
                    }
                }
                None => {
                    let resolved_delta: U256 = delta.try_into().with_context(|| {
                        format!(
                            "Negative delta for new position with id {position_id} for owner {owner}",
                        )
                    })?;

                    positions.insert_base_position(ConcentratedAmmPoolLiquidityPosition {
                        id: position_id,
                        owner,
                        liquidity: resolved_delta,
                        lower_tick,
                        upper_tick,
                        tokenized_vault_id,
                    });
                }
            },
            ConcentratedAmmPoolUpdateEvent::LiquidityTransfer { position_id, to } => {
                // here we don't throw if we don't find the position as it might have been blacklisted
                // for example
                if let Some(position) = positions.base_position_by_id(&position_id) {
                    position.owner = to;
                }
            }
            ConcentratedAmmPoolUpdateEvent::SwapChange {
                tick,
                sqrt_price_x96,
            } => {
                let target = &mut self.target();
                target.tick = Some(tick);
                target.sqrt_price_x96 = Some(sqrt_price_x96);
            }
            ConcentratedAmmPoolUpdateEvent::TokenizedVault(update) => match update {
                TokenizedVaultUpdateEvent::LiquidityChange {
                    vault_id,
                    owner,
                    delta,
                } => {
                    if let Some(tokenized_vault) = positions.tokenized_vault_by_id(&vault_id) {
                        tokenized_vault.apply_shares_delta(owner, delta)?;
                    }
                }
                TokenizedVaultUpdateEvent::LiquidityTransfer {
                    vault_id,
                    owner,
                    to,
                    amount,
                } => {
                    if let Some(tokenized_vault) = positions.tokenized_vault_by_id(&vault_id) {
                        tokenized_vault.apply_shares_delta(owner, -amount)?;
                        tokenized_vault.apply_shares_delta(to, amount)?;
                    }
                }
            },
        };

        Ok(())
    }

    fn finalize(self) -> anyhow::Result<ProcessedBundle> {
        self.finalize()
    }
}

pub struct ConcentratedAmmPoolLiquidityMarker;

#[async_trait::async_trait]
impl CampaignProcessor<ConcentratedAmmPoolLiquidityMarker> for AmmPoolLiquidityTarget {
    async fn process(
        mut self,
        _: ConcentratedAmmPoolLiquidityMarker,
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

        let data_source = data_sources_registry.try_get_concentrated_liquidity_processable_dex(chain_type, chain_id, &self.dex).with_context(|| format!("Could not find concentrated liquidity data source for dex {} in chain with type {} and id {}", &self.dex, chain_type, chain_id))?;

        enforce_data_source_ready(
            data_source,
            distribution_period.to,
            "Concentrated liquidity AMM",
            &self.dex,
        )
        .await?;

        let positions = if !distribution_period.needs_initialization {
            db.get_campaign_concentrated_amm_pool_liquidity_positions(
                chain_type,
                chain_id,
                campaign.id,
            )
            .await?
        } else {
            tracing::info!("Activating campaign with id {}", campaign.id);

            let campaign_activation_block = resolver_client
                .resolve_block_at(chain_type, chain_id, campaign.from)
                .await
                .with_context(|| {
                    format!("Could not resolve block at timestamp {}", campaign.from)
                })?;

            let pool_state = data_source
                .fetch_pool_state_at_block(campaign_activation_block.number, self.pool)
                .await
                .with_context(|| {
                    format!(
                        "Could not fetch pool state at block number {}",
                        campaign_activation_block.number
                    )
                })?;
            self.tick = Some(pool_state.tick);
            self.sqrt_price_x96 = Some(pool_state.sqrt_price_x96);

            let positions = data_source
                .fetch_concentrated_positions_at_block(campaign_activation_block.number, self.pool)
                .await
                .with_context(|| {
                    format!(
                        "Could not fetch initial campaign positions at block number number {}",
                        campaign_activation_block.number
                    )
                })?;

            campaign.updated_at = Some(campaign.from);

            positions
        };

        let campaign_id = campaign.id;
        process_initialized_concentrated_amm_pool_liquidity_campaign(
            chain_type,
            chain_id,
            db,
            campaign,
            self,
            distribution_period,
            data_source,
            positions,
            additional_whitelist,
            additional_blacklist,
        )
        .await
        .with_context(|| format!("Could not process initialized campaign with id {campaign_id}"))
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn process_initialized_concentrated_amm_pool_liquidity_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    campaign: Campaign,
    target: AmmPoolLiquidityTarget,
    distribution_period: DistributionPeriod,
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    positions: ConcentratedAmmPoolLiquidityPositions,
    additional_whitelist: Option<Vec<Address>>,
    additional_blacklist: Option<Vec<Address>>,
) -> anyhow::Result<ProcessedBundle> {
    let campaign_pool_id = target.pool;

    let processed_kpi = process_kpi(
        db.clone(),
        chain_type,
        chain_id,
        target.pool,
        distribution_period,
        campaign.specification.as_ref(),
    )
    .await
    .context("Could not process KPI")?;

    let ProcessedWhitelistAndBlacklist {
        whitelist,
        blacklist,
    } = process_whitelist_and_blacklist(
        campaign.specification.as_ref(),
        additional_whitelist.clone(),
        additional_blacklist.clone(),
    );

    let partition_weights = if let Some(weighting) = campaign
        .specification
        .as_ref()
        .and_then(|specification| specification.weighting.as_ref())
    {
        [
            checked_mul([weighting.token0.try_into()?, U256_PPM_TO_WAD_MULTIPLIER])
                .context("Could not scale token 0 weighting factor to wad")?,
            checked_mul([weighting.token1.try_into()?, U256_PPM_TO_WAD_MULTIPLIER])
                .context("Could not scale token 1 weighting factor to wad")?,
            checked_mul([weighting.liquidity.try_into()?, U256_PPM_TO_WAD_MULTIPLIER])
                .context("Could not scale liquidity weighting factor to wad")?,
        ]
    } else {
        [U256::ZERO, U256::ZERO, U256_WAD]
    };

    let mut distributor = Distributor::new(
        chain_type,
        campaign,
        target,
        distribution_period,
        partition_weights,
        positions,
        Some(processed_kpi),
        whitelist,
        blacklist,
    )
    .await?;

    let updates = data_source
        .fetch_concentrated_updates_in_range(
            campaign_pool_id,
            distribution_period.from,
            distribution_period.to,
        )
        .await
        .with_context(|| {
            format!(
                "Could not fetch pool updates in range {} to {}",
                distribution_period.from, distribution_period.to
            )
        })?;

    for update in updates.into_iter() {
        distributor
            .process(update)
            .context("Could not process update")?;
    }

    distributor.finalize()
}
