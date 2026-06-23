use std::sync::Arc;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address, campaign_target::AmmPoolLiquidityTarget, chain_type::ChainType,
        positions::ConcentratedAmmPoolLiquidityPosition,
    },
};
use metrom_data_sources::traits::{
    Update,
    amm::concentrated_liquidity::{
        ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityProcessableAmmDataSource,
    },
    tokenized_vault::TokenizedVaultUpdateEvent,
};
use metrom_resolver_client::ResolverClient;

use crate::{
    constants::DURATION_7_MINUTES_AND_A_HALF_SECONDS,
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, distributor::Distributor, process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, DistributablePosition, DistributionPeriod, FixedAprData, ProcessCampaignContext,
        ProcessedBundle, UpdatesProcessor,
    },
    utils::{checked_div, checked_mul, checked_mul_div},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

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
            .token_tvls(target.amm, current_pool_tick, current_pool_sqrt_price_x96)
            .unwrap_or(Some((U256::ZERO, U256::ZERO)))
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
                    U256_1_000_000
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

                    checked_mul_div(intersecting_range, U256_1_000_000, full_range).context(
                        "Could not calculate intersecting range percentage over the full range",
                    )?
                }
            } else {
                U256_1_000_000
            };

            let numerator = checked_mul([self.liquidity, price_range_liquidity_multiplier])
                .context("Could not multiply liquidity by multiplier")?;

            weights[2] = checked_div(numerator, U256_1_000_000)
                .context("Could not calculate liquidity weight")?;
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

pub async fn process_concentrated_amm_pool_liquidity_target(
    target: AmmPoolLiquidityTarget,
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
        fixed_apr_data,
        additional_whitelist,
        additional_blacklist,
    } = context;

    let data_source = data_sources_registry
            .try_get_concentrated_liquidity_processable_dex(chain_type, chain_id, &target.dex)
            .with_context(|| format!(
                "Could not find concentrated liquidity data source for dex {} in chain with type {} and id {}",
                &target.dex,
                chain_type,
                chain_id
            ))?;

    if !data_source
        .pool_ready(target.pool, distribution_period.to)
        .await
        .with_context(|| {
            format!(
                "Could not determine ready state for Concentrated liquidity AMM data source for brand {}",
                &target.dex
            )
        })?
    {
        anyhow::bail!(
            "Concentrated liquidity AMM data source for brand {} is not ready",
            &target.dex
        );
    }

    if distribution_period.needs_initialization {
        campaign.updated_at = Some(campaign.from);
    };

    let campaign_id = campaign.id;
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
    .with_context(|| format!("Could not process initialized campaign with id {campaign_id}"))
}

#[allow(clippy::too_many_arguments)]
pub async fn process_initialized_concentrated_amm_pool_liquidity_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    resolver_client: Arc<ResolverClient>,
    campaign: Campaign,
    target: AmmPoolLiquidityTarget,
    distribution_period: DistributionPeriod,
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    fixed_apr_data: Option<FixedAprData>,
    additional_whitelist: Option<Vec<Address>>,
    additional_blacklist: Option<Vec<Address>>,
) -> anyhow::Result<ProcessedBundle> {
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
            weighting.token0.try_into()?,
            weighting.token1.try_into()?,
            weighting.liquidity.try_into()?,
        ]
    } else {
        [U256::ZERO, U256::ZERO, U256_1_000_000]
    };

    let campaign_id = campaign.id;

    if data_source.supports_fetch_concentrated_updates_in_range() {
        process_events_campaign(
            chain_type,
            chain_id,
            data_source,
            db.clone(),
            resolver_client.clone(),
            distribution_period,
            target,
            campaign,
            partition_weights,
            fixed_apr_data,
            whitelist,
            blacklist,
        )
        .await
        .with_context(|| {
            format!("Could not process realtime events campaign with id {campaign_id}")
        })
    } else {
        process_no_events_campaign(
            chain_type,
            chain_id,
            db,
            data_source,
            resolver_client.clone(),
            distribution_period,
            target,
            campaign,
            partition_weights,
            fixed_apr_data,
            whitelist,
            blacklist,
        )
        .await
        .with_context(|| format!("Could not process no events campaign with id {campaign_id}"))
    }
}

#[allow(clippy::too_many_arguments)]
async fn process_events_campaign(
    chain_type: ChainType,
    chain_id: i32,
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    db: Arc<Db>,
    resolver_client: Arc<ResolverClient>,
    distribution_period: DistributionPeriod,
    mut target: AmmPoolLiquidityTarget,
    campaign: Campaign,
    partition_weights: [U256; 3],
    fixed_apr_data: Option<FixedAprData>,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
) -> anyhow::Result<ProcessedBundle> {
    let positions = if !distribution_period.needs_initialization {
        db.get_campaign_concentrated_amm_pool_liquidity_positions(chain_type, chain_id, campaign.id)
            .await?
    } else {
        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await?;

        update_pool_state(data_source, campaign_activation_block.number, &mut target).await?;

        data_source
            .fetch_concentrated_positions_at_block(campaign_activation_block.number, target.pool)
            .await?
    };

    let pool_id = target.pool;

    let mut distributor = Distributor::new(
        chain_type,
        chain_id,
        db,
        campaign,
        target,
        distribution_period,
        partition_weights,
        positions,
        fixed_apr_data,
        whitelist,
        blacklist,
    )
    .await?;

    let updates = data_source
        .fetch_concentrated_updates_in_range(
            pool_id,
            distributor.distribution_period.from,
            distributor.distribution_period.to,
        )
        .await
        .with_context(|| {
            format!(
                "Could not fetch pool updates in range {} to {}",
                distributor.distribution_period.from, distributor.distribution_period.to
            )
        })?;

    for update in updates {
        distributor
            .process(update)
            .context("Could not process update")?;
    }

    distributor.finalize()
}

#[allow(clippy::too_many_arguments)]
async fn process_no_events_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    resolver_client: Arc<ResolverClient>,
    distribution_period: DistributionPeriod,
    target: AmmPoolLiquidityTarget,
    campaign: Campaign,
    partition_weights: [U256; 3],
    fixed_apr_data: Option<FixedAprData>,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
) -> anyhow::Result<ProcessedBundle> {
    // Here we use a mechanism to avoid temporary data source interruprions to mess up the campaign's distributions.
    // With realtime events we don't have this issue, because as soon as the data source comes back, we can simply
    // fetch the events that happened "meanwhile" and replay the pool's history, not losing anything.
    // If we can't use events though, and we just fetch spot positions, and the data source goes away for any period of
    // time, we would lose that period of time. As such, we need to have a sort of maximum time cutoff to subdivide this
    // lost time and fetch positions state there, "in between".

    let mut distributor = Distributor::new(
        chain_type,
        chain_id,
        db,
        campaign,
        target,
        distribution_period,
        partition_weights,
        vec![].into(), // this will be set later on
        fixed_apr_data,
        whitelist,
        blacklist,
    )
    .await?;

    loop {
        let current_updated_at = distributor.campaign().updated_at.with_context(|| {
            format!(
                "No update at is set for campaign with id {}",
                distributor.campaign().id
            )
        })?;

        let new_updated_at = (current_updated_at + DURATION_7_MINUTES_AND_A_HALF_SECONDS)
            .min(distributor.distribution_period.to);

        let block = resolver_client
            .resolve_block_at(chain_type, chain_id, new_updated_at)
            .await
            .with_context(|| format!("Could not resolve block at timestamp {new_updated_at}"))?;
        let block = block.number;

        update_pool_state(data_source, block, distributor.target()).await?;

        let positions = data_source
            .fetch_concentrated_positions_at_block(block, distributor.target().pool)
            .await?;

        distributor.set_positions(positions);
        distributor.distribute(new_updated_at)?;
        distributor.campaign().updated_at = Some(new_updated_at);

        if new_updated_at == distributor.distribution_period.to {
            break;
        }
    }

    distributor.finalize()
}

async fn update_pool_state(
    data_source: &dyn ConcentratedLiquidityProcessableAmmDataSource,
    block_number: i64,
    target: &mut AmmPoolLiquidityTarget,
) -> anyhow::Result<()> {
    let pool_state = data_source
        .fetch_pool_state_at_block(block_number, target.pool)
        .await
        .with_context(|| {
            format!(
                "Could not fetch concentrated liquidity pool state at block number {block_number}"
            )
        })?;

    target.tick = Some(pool_state.tick);
    target.sqrt_price_x96 = Some(pool_state.sqrt_price_x96);

    Ok(())
}

#[cfg(test)]
mod test {
    use alloy::primitives::{B256, Bytes, address};
    use chrono::DateTime;
    use metrom_commons::types::{
        amm::Amm,
        positions::{ConcentratedAmmPoolLiquidityPositions, TokenizedVaultPosition},
        specification::{
            Distribution, FixedDistribution, KpiDistribution, KpiGoal, PriceRange, Specification,
            Weighting,
        },
    };

    use crate::test_concentrated_liquidity_updates_processor_scenario;

    #[mockall_double::double]
    use crate::db::Db;

    use super::*;

    #[tokio::test]
    async fn test_success_no_liquidity() {
        let reward_token_address = Address::random();
        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token_address,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None
                    }
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(reward_token_address),
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: owner,
                            token_address: Some(reward_token_address),
                            amount: "5000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_no_liquidity_points() {
        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: Some("10000000000000000000".parse::<U256>().unwrap()),
            rewards: [],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 0,
                    matches: []
                },
                points_distributions: {
                    length: 1,
                    matches: [{
                        account: owner,
                        amount: "5000000000000000000".parse().unwrap()
                    }]
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_points() {
        let reward_token = Address::random();
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: Some("10000000000000000000".parse::<U256>().unwrap()),
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 0,
                    matches: []
                },
                points_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_rewards() {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(first_reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(second_reward_token),
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(first_reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(second_reward_token),
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 100.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 100.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 3,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(reward_token),
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "3750000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "1250000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: Some(0.5),
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 100.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: Some(0.5),
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 100.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 3,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "5625000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "1875000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound()
     {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(-0.5),
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(reward_token),
                            amount: "10000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound()
     {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification:  Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(200.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound()
     {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(200.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound()
     {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(250.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(1.5),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 200.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(first_reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(second_reward_token),
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(first_reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(second_reward_token),
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 100.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 6,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(first_reward_token),
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(second_reward_token),
                            amount: "1000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(first_reward_token),
                            amount: "3750000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(second_reward_token),
                            amount: "750000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(first_reward_token),
                            amount: "1250000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(second_reward_token),
                            amount: "250000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: Some(0.5),
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 100.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(first_reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(second_reward_token),
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(first_reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(second_reward_token),
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements_multiple_review()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: Some(0.5),
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 100.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 6,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(first_reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(second_reward_token),
                            amount: "500000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(first_reward_token),
                            amount: "5625000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(second_reward_token),
                            amount: "1125000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(first_reward_token),
                            amount: "1875000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(second_reward_token),
                            amount: "375000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(-0.5),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(first_reward_token),
                            amount: "10000000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(second_reward_token),
                            amount: "2000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(100.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(0.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(first_reward_token),
                            amount: "10000000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(second_reward_token),
                            amount: "2000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: Some(0.5),
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(200.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(first_reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(second_reward_token),
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(first_reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(second_reward_token),
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    price_range: None,
                    weighting: None,
                    distribution: Some(Distribution::Kpi(KpiDistribution {
                        minimum_payout_percentage: Some(0.5),
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }))
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(250.0)),
            fixed_apr_data: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: Some(1.5),
                rewards_distributions: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(first_reward_token),
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: Some(second_reward_token),
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(first_reward_token),
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(second_reward_token),
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_price_range_rewards() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: None,
                    price_range: Some(PriceRange {
                        from: -1,
                        to: 1
                    }),
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                // this one should have full weight as the range matches with
                // the incentivized subrange
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -1,
                    upper_tick: 1,
                    tokenized_vault_id: None,
                },
                // this one should have reduced weight due to the wide range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -10,
                    upper_tick: 10,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "9090909090909090909".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "909090909090909090".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_price_range_rewards_not_fully_contained_range() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: None,
                    price_range: Some(PriceRange {
                        from: 0,
                        to: 100
                    }),
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(25),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                // this position is only 50% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -25,
                    upper_tick: 25,
                    tokenized_vault_id: None,
                },
                // this position is only 75% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 125,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "4000000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "6000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_price_range_rewards_not_fully_contained_range_remove_event() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: None,
                    price_range: Some(PriceRange {
                        from: 0,
                        to: 100
                    }),
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(25),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                // this position is only 50% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -25,
                    upper_tick: 25,
                    tokenized_vault_id: None,
                },
                // this position is only 75% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 125,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [
                // simulate a full liq removal at second 5 for the second position
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::from_static(&[1u8]),
                            owner: second_owner,
                            delta: "-5000000000000000000".parse().unwrap(),
                            lower_tick: 25,
                            upper_tick: 125,
                            tokenized_vault_id: None,
                        }
                }
            ],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "7000000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "3000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_reward_non_overlapping_price_range() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: None,
                    price_range: Some(PriceRange {
                        from: 0,
                        to: 100
                    }),
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                // this position is entirely below the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -25,
                    upper_tick: -10,
                    tokenized_vault_id: None,
                },
                // this position is entirely above the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 125,
                    upper_tick: 150,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(reward_token),
                            amount: "10000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_reward_fully_contained_price_range() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: None,
                    price_range: Some(PriceRange {
                        from: 0,
                        to: 100
                    }),
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(25),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                // these positions are both fully contained in the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 50,
                    tokenized_vault_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 100,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "5000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_generic_conditions_alm_strategy() {
        let reward_token = Address::random();
        let tokenized_vault_id = Bytes::from_static(&[0u8, 1u8, 2u8, 3u8]);
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();
        let third_owner = "0x0000000000000000000000000000000000000003"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: None,
                    price_range: None,
                    weighting: None
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -100,
                    upper_tick: 100,
                    tokenized_vault_id: None,
                },
                // The ALM strategy's underlying position
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -1000,
                    upper_tick: 2000,
                    tokenized_vault_id: Some(tokenized_vault_id.clone())
                }
            ],
            tokenized_vault_positions: [
                TokenizedVaultPosition {
                    owner: second_owner,
                    shares: "800000".parse().unwrap(),
                    vault_id: tokenized_vault_id.clone()
                },
                TokenizedVaultPosition {
                    owner: third_owner,
                    shares: "200000".parse().unwrap(),
                    vault_id: tokenized_vault_id
                }
            ],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 3,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "4000000000000000000".parse().unwrap()
                        },
                        {
                            account: third_owner,
                            token_address: Some(reward_token),
                            amount: "1000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_reward_position_on_one_tick() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: None,
                    price_range: Some(PriceRange {
                        from: 0,
                        to: 100
                    }),
                    weighting: None
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 0,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "10000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_reward_position_with_mixed_weighting() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();
        let third_owner = "0x0000000000000000000000000000000000000003"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: None,
                    price_range: None,
                    weighting: Some(Weighting {
                        token0: 400_000,
                        token1: 400_000,
                        liquidity: 200_000
                    })
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(0),
                    sqrt_price_x96: Some("79228162514264337593543950336".parse().unwrap())
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "1343424997544".parse().unwrap(),
                    lower_tick: -300,
                    upper_tick: 300,
                    tokenized_vault_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "59303995694557".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 10,
                    tokenized_vault_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[2u8]),
                    owner: third_owner,
                    liquidity: "100000000000000".parse().unwrap(),
                    lower_tick: -100,
                    upper_tick: -50,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "5655805558234687825".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: Some(reward_token),
                            amount: "4344194441765312173".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_reward_position_with_additional_whitelist_item() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();
        let third_owner = "0x0000000000000000000000000000000000000003"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: None,
                    price_range: None,
                    weighting: None
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(0),
                    sqrt_price_x96: Some("79228162514264337593543950336".parse().unwrap())
                }
            },
            additional_whitelist_items: [first_owner],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "1000".parse().unwrap(),
                    lower_tick: -300,
                    upper_tick: 300,
                    tokenized_vault_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "1000".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 10,
                    tokenized_vault_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[2u8]),
                    owner: third_owner,
                    liquidity: "1000".parse().unwrap(),
                    lower_tick: -100,
                    upper_tick: 50,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: None,
            updates: [],
            assertions: {
                campaign_to: None,
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: first_owner,
                            token_address: Some(reward_token),
                            amount: "10000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_position_with_fixed_apr_shortened_campaign() {
        let reward_token = Address::random();
        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: Some(Distribution::Fixed(FixedDistribution {
                        apr: 3.1536,
                    })),
                    price_range: None,
                    weighting: None
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(0),
                    sqrt_price_x96: Some("79228162514264337593543950336".parse().unwrap())
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner,
                    liquidity: "1000".parse().unwrap(),
                    lower_tick: -300,
                    upper_tick: 300,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "1000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: Some(FixedAprData {
                usd_tvl: 1_000.0,
                total_rewards_usd_value: 0.1,
                remaining_rewards_usd_value: 0.0005
            }),
            updates: [],
            assertions: {
                campaign_to: Some(DateTime::from_timestamp(5, 0).unwrap().naive_utc()),
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: owner,
                            token_address: Some(reward_token),
                            amount: "1000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_position_with_fixed_apr_buffered() {
        let reward_token = Address::random();
        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(86_400, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: Some(Distribution::Fixed(FixedDistribution {
                        apr: 0.1,
                    })),
                    price_range: None,
                    weighting: None
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(0),
                    sqrt_price_x96: Some("79228162514264337593543950336".parse().unwrap())
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner,
                    liquidity: "1000".parse().unwrap(),
                    lower_tick: -300,
                    upper_tick: 300,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "1000000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: Some(FixedAprData {
                usd_tvl: 1_000.0,
                total_rewards_usd_value: 0.274,
                remaining_rewards_usd_value: 0.274
            }),
            updates: [],
            assertions: {
                campaign_to: Some(DateTime::from_timestamp(86_400, 0).unwrap().naive_utc()),
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(reward_token),
                            amount: "100000000000000000".parse().unwrap()
                        },
                        {
                            account: owner,
                            token_address: Some(reward_token),
                            amount: "999900000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_position_with_fixed_apr_specific_scenario() {
        let reward_token = address!("0xa80a089de4720f8cffa34dac70f6b648832a0ddb").into();
        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(31_536_000, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    distribution: Some(Distribution::Fixed(FixedDistribution {
                        apr: 0.1,
                    })),
                    price_range: None,
                    weighting: None
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(0),
                    sqrt_price_x96: Some("79228162514264337593543950336".parse().unwrap())
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner,
                    liquidity: "1000".parse().unwrap(),
                    lower_tick: -300,
                    upper_tick: 300,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "100000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            fixed_apr_data: Some(FixedAprData {
                usd_tvl: 1_000.0,
                total_rewards_usd_value: 100.0,
                remaining_rewards_usd_value: 100.0
            }),
            updates: [],
            assertions: {
                campaign_to: Some(DateTime::from_timestamp(31_536_000, 0).unwrap().naive_utc()),
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: owner,
                            token_address: Some(reward_token),
                            amount: "100000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }
}
