use std::sync::Arc;

use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address, campaign_target::AmmPoolLiquidityTarget, chain_type::ChainType,
        positions::BaseWeightedPosition,
    },
};
use metrom_data_sources::traits::{
    BaseUpdateEvent, Update, amm::full_range_liquidity::FullRangeLiquidityProcessableAmmDataSource,
    tokenized_vault::TokenizedVaultUpdateEvent,
};
use metrom_resolver_client::ResolverClient;

use crate::{
    constants::DURATION_7_MINUTES_AND_A_HALF_SECONDS,
    tasks::campaigns::process::{
        DistributionPeriod, ProcessedWhitelistAndBlacklist,
        distributor::{Distributor, ProcessedKpi},
        enforce_data_source_ready, process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, ProcessCampaignContext,
        ProcessedBundle, UpdatesProcessor,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::process_kpi;

impl DistributablePosition<AmmPoolLiquidityTarget, 1> for BaseWeightedPosition {
    fn weights(
        &self,
        _: &Campaign,
        _: &AmmPoolLiquidityTarget,
        _: [U256; 1],
    ) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

impl UpdatesProcessor<AmmPoolLiquidityTarget, 1, BaseWeightedPosition, BaseUpdateEvent>
    for Distributor<AmmPoolLiquidityTarget, 1, BaseWeightedPosition>
{
    fn process(&mut self, update: Update<BaseUpdateEvent>) -> anyhow::Result<()> {
        self.distribute(update.timestamp)?;

        let positions = self.positions();

        match update.event {
            BaseUpdateEvent::LiquidityChange {
                position_id,
                owner,
                delta,
                tokenized_vault_id,
            } => match positions.base_position_by_id(&position_id) {
                Some(position) => {
                    position.apply_weight_delta_no_negative_weight(delta)?;
                }
                None => {
                    let resolved_delta: U256 = delta.try_into().with_context(|| {
                        format!(
                            "Negative delta for new position with id {position_id} for owner {owner}",
                        )
                    })?;

                    positions.insert_base_position(BaseWeightedPosition::new_non_negative(
                        position_id,
                        owner,
                        resolved_delta,
                        tokenized_vault_id,
                    ));
                }
            },
            BaseUpdateEvent::LiquidityTransfer { from, to, amount } => {
                let signed_amount = I256::from_raw(amount);

                match positions.base_position_by_id(&from.into()) {
                    None => {
                        return Err(anyhow::anyhow!(
                            "No source position owned by {from} while processing a liquidity transfer event"
                        ));
                    }
                    Some(position) => {
                        position.apply_weight_delta_no_negative_weight(-signed_amount)?;
                    }
                }

                let to_bytes = to.into();
                match positions.base_position_by_id(&to_bytes) {
                    Some(position) => {
                        position.apply_weight_delta_no_negative_weight(signed_amount)?
                    }
                    None => positions.insert_base_position(BaseWeightedPosition::new_non_negative(
                        to_bytes, to, amount, None,
                    )),
                };
            }

            BaseUpdateEvent::TokenizedVault(event) => match event {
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

pub struct FullRangeAmmPoolLiquidityMarker;

#[async_trait::async_trait]
impl CampaignProcessor<FullRangeAmmPoolLiquidityMarker> for AmmPoolLiquidityTarget {
    async fn process(
        self,
        _: FullRangeAmmPoolLiquidityMarker,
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

        let data_source = data_sources_registry
            .try_get_full_range_liquidity_processable_dex(chain_type, chain_id, &self.dex)
            .with_context(|| format!(
                "Could not find full range liquidity data source for dex {} in chain with type {} and id {}",
                &self.dex,
                chain_type,
                chain_id
            ))?;

        enforce_data_source_ready(
            data_source,
            distribution_period.to,
            "Full range liquidity AMM",
            &self.dex,
        )
        .await?;

        if distribution_period.needs_initialization {
            campaign.updated_at = Some(campaign.from);
        };

        process_initialized_full_range_amm_pool_liquidity_campaign(
            chain_type,
            chain_id,
            db,
            resolver_client,
            campaign,
            self,
            distribution_period,
            data_source,
            additional_whitelist,
            additional_blacklist,
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn process_initialized_full_range_amm_pool_liquidity_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    resolver_client: Arc<ResolverClient>,
    campaign: Campaign,
    target: AmmPoolLiquidityTarget,
    distribution_period: DistributionPeriod,
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    additional_whitelist: Option<Vec<Address>>,
    additional_blacklist: Option<Vec<Address>>,
) -> anyhow::Result<ProcessedBundle> {
    let processed_kpi = process_kpi(
        db.clone(),
        chain_type,
        chain_id,
        target.pool,
        distribution_period,
        campaign.specification.as_ref(),
    )
    .await?;

    let ProcessedWhitelistAndBlacklist {
        whitelist,
        blacklist,
    } = process_whitelist_and_blacklist(
        campaign.specification.as_ref(),
        additional_whitelist.clone(),
        additional_blacklist.clone(),
    );

    let campaign_id = campaign.id;

    if data_source.supports_fetch_full_range_updates_in_range() {
        process_events_campaign(
            chain_type,
            chain_id,
            data_source,
            db,
            resolver_client,
            distribution_period,
            target,
            campaign,
            processed_kpi,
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
            data_source,
            resolver_client,
            distribution_period,
            target,
            campaign,
            processed_kpi,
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
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    db: Arc<Db>,
    resolver_client: Arc<ResolverClient>,
    distribution_period: DistributionPeriod,
    target: AmmPoolLiquidityTarget,
    campaign: Campaign,
    processed_kpi: ProcessedKpi,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
) -> anyhow::Result<ProcessedBundle> {
    let positions = if !distribution_period.needs_initialization {
        db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
            .await?
            .into()
    } else {
        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await?;

        data_source
            .fetch_full_range_positions_at_block(campaign_activation_block.number, target.pool)
            .await?
    };

    let pool_id = target.pool;

    let mut distributor = Distributor::new(
        chain_type,
        campaign,
        target,
        distribution_period,
        [U256_1_000_000],
        positions,
        Some(processed_kpi),
        whitelist,
        blacklist,
    )
    .await?;

    let updates = data_source
        .fetch_full_range_updates_in_range(
            pool_id,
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
    data_source: &dyn FullRangeLiquidityProcessableAmmDataSource,
    resolver_client: Arc<ResolverClient>,
    distribution_period: DistributionPeriod,
    target: AmmPoolLiquidityTarget,
    campaign: Campaign,
    processed_kpi: ProcessedKpi,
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
        campaign,
        target,
        distribution_period,
        [U256_1_000_000],
        vec![].into(), // this will be set later on
        Some(processed_kpi),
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
            .min(distribution_period.to);

        let block = resolver_client
            .resolve_block_at(chain_type, chain_id, new_updated_at)
            .await
            .with_context(|| format!("Could not resolve block at timestamp {new_updated_at}"))?;
        let block = block.number;

        let positions = data_source
            .fetch_full_range_positions_at_block(block, distributor.target().pool)
            .await?;

        distributor.set_positions(positions);
        distributor.distribute(new_updated_at)?;
        distributor.campaign().updated_at = Some(new_updated_at);

        if new_updated_at == distribution_period.to {
            break;
        }
    }

    distributor.finalize()
}

#[cfg(test)]
mod test {
    use std::{cmp::Ordering, sync::Arc};

    use alloy::primitives::{B256, Bytes};
    use chrono::{DateTime, NaiveDateTime};
    use metrom_commons::types::{
        amm::Amm,
        amm_pool_id::AmmPoolId,
        chain_type::ChainType,
        distributable::Distributable,
        positions::BaseWeightedPositions,
        specification::{Distribution, KpiDistribution, KpiGoal, Specification},
    };

    #[mockall_double::double]
    use crate::db::Db;
    use crate::{
        tasks::campaigns::process::{amm_pool_liquidity::process_kpi, process_distribution_period},
        test_full_range_updates_processor_scenario,
    };

    use super::*;

    async fn mock_average_tvl(
        db: &mut Db,
        chain_type: ChainType,
        chain_id: i32,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
        tvl: Option<f64>,
    ) {
        db.expect_get_average_amm_pool_tvl_in_range()
            .times(1)
            .withf(
                move |arg_chain_type, arg_chain_id, arg_pool_id, arg_from, arg_to| {
                    assert_eq!(*arg_chain_type, chain_type);
                    assert_eq!(*arg_chain_id, chain_id);
                    assert_eq!(*arg_pool_id, pool_id);
                    assert_eq!(*arg_from, from);
                    assert_eq!(*arg_to, to);
                    true
                },
            )
            .return_once(move |_, _, _, _, _| Ok(tvl));
    }

    #[tokio::test]
    async fn test_success_no_liquidity() {
        let reward_token = Address::random();
        let owner = Address::random();

        test_full_range_updates_processor_scenario!({
            position_type: BaseWeightedPosition,
            update_type: BaseUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::Nuri,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: Some(reward_token),
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: Bytes::new(),
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        BaseUpdateEvent::LiquidityChange {
                            position_id: owner.into(),
                            owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            tokenized_vault_id: None,
                        }
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: Some(reward_token),
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: owner,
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
    async fn test_success_no_liquidity_points() {
        let db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            // 1 point
            distributables: vec![Distributable {
                asset: None,
                amount: "10000000000000000000".parse().unwrap(),
                remaining: "10000000000000000000".parse().unwrap(),
            }],
            updated_at: Some(from),
            specification: None,
        };
        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: Address::random().into(),
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: owner.into(),
                    owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let assignments = finalized.assignments;
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 1);
        assert!(kpi_measurement.is_none());

        let assignment = assignments.first().unwrap();
        assert_eq!(assignment.account, owner);
        assert!(assignment.asset.is_none());
        assert_eq!(
            assignment.amount,
            "5000000000000000000".parse::<U256>().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Distributable {
            asset: Some(reward_token),
            amount: reward_amount,
            remaining: reward_amount,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward],
            updated_at: Some(from),
            specification: None,
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            chain_id,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 2);
        assert!(kpi_measurement.is_none());

        assignments.sort_by(|a, b| a.account.cmp(&b.account));

        let first_reward_assignment = assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = assignments.last().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(
            second_reward_assignment.asset.unwrap(),
            reward_token.clone()
        );
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_points() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            // 1 point
            distributables: vec![Distributable {
                asset: None,
                amount: "10000000000000000000".parse().unwrap(),
                remaining: "10000000000000000000".parse().unwrap(),
            }],
            updated_at: Some(from),
            specification: None,
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            chain_id,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 2);
        assert!(kpi_measurement.is_none());

        assignments.sort_by(|a, b| a.account.cmp(&b.account));

        let first_reward_assignment = assignments.first().unwrap();
        assert!(first_reward_assignment.asset.is_none());
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = assignments.last().unwrap();
        assert!(second_reward_assignment.asset.is_none());
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_rewards() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Distributable {
            asset: Some(reward_token_1),
            amount: reward_amount_1,
            remaining: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Distributable {
            asset: Some(reward_token_2),
            amount: reward_amount_2,
            remaining: reward_amount_2,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward_1, reward_2],
            updated_at: Some(from),
            specification: None,
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            chain_id,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 4);
        assert!(kpi_measurement.is_none());

        assignments.sort_by(|a, b| {
            let by_account = a.account.cmp(&b.account);
            if by_account == Ordering::Equal {
                a.asset.cmp(&b.asset)
            } else {
                by_account
            }
        });

        let mut reward_assignments_iter = assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            second_reward_assignment.amount,
            "1500000".parse::<U256>().unwrap()
        );

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            fourth_reward_assignment.amount,
            "500000".parse::<U256>().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Distributable {
            asset: Some(reward_token),
            amount: reward_amount,
            remaining: reward_amount,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(&mut db, ChainType::Evm, chain_id, pool_id, from, to, None).await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.asset.cmp(&b.asset)
            } else {
                ordering
            }
        });

        assert_eq!(assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        let mut reward_assignments_iter = assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Distributable {
            asset: Some(reward_token),
            amount: reward_amount,
            remaining: reward_amount,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 3);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO_B160);
        assert_eq!(recoverable_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "5000000000000000000".parse::<U256>().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "3750000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "1250000000000000000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Distributable {
            asset: Some(reward_token),
            amount: reward_amount,
            remaining: reward_amount,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(&mut db, ChainType::Evm, chain_id, pool_id, from, to, None).await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements() {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Distributable {
            asset: Some(reward_token),
            amount: reward_amount,
            remaining: reward_amount,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 3);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO_B160);
        assert_eq!(recoverable_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "5625000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "1875000000000000000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Distributable {
            asset: Some(reward_token),
            amount: reward_amount,
            remaining: reward_amount,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 1);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO_B160);
        assert_eq!(recoverable_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, -0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Distributable {
            asset: Some(reward_token),
            amount: reward_amount,
            remaining: reward_amount,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(100.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 1);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO_B160);
        assert_eq!(recoverable_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Distributable {
            asset: Some(reward_token),
            amount: reward_amount,
            remaining: reward_amount,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(200.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;
        assignments.sort_by(|a, b| a.account.cmp(&b.account));

        assert_eq!(assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        let first_reward_assignment = assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = assignments.last().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Distributable {
            asset: Some(reward_token),
            amount: reward_amount,
            remaining: reward_amount,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(250.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;
        assignments.sort_by(|a, b| a.account.cmp(&b.account));

        assert_eq!(assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        let first_reward_assignment = assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Distributable {
            asset: Some(reward_token_1),
            amount: reward_amount_1,
            remaining: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Distributable {
            asset: Some(reward_token_2),
            amount: reward_amount_2,
            remaining: reward_amount_2,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward_1, reward_2],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(&mut db, ChainType::Evm, chain_id, pool_id, from, to, None).await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.asset.cmp(&b.asset)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            second_reward_assignment.amount,
            "1500000".parse::<U256>().unwrap()
        );

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            fourth_reward_assignment.amount,
            "500000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Distributable {
            asset: Some(reward_token_1),
            amount: reward_amount_1,
            remaining: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Distributable {
            asset: Some(reward_token_2),
            amount: reward_amount_2,
            remaining: reward_amount_2,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward_1, reward_2],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 6);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.asset.cmp(&b.asset)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = assignments.into_iter();

        let recoverable_reward_assignment_1 = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment_1.account, Address::ZERO_B160);
        assert_eq!(
            recoverable_reward_assignment_1.asset.unwrap(),
            reward_token_1
        );
        assert_eq!(
            recoverable_reward_assignment_1.amount,
            "5000000000000000000".parse::<U256>().unwrap()
        );

        let recoverable_reward_assignment_2 = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment_2.account, Address::ZERO_B160);
        assert_eq!(
            recoverable_reward_assignment_2.asset.unwrap(),
            reward_token_2
        );
        assert_eq!(
            recoverable_reward_assignment_2.amount,
            "1000000".parse::<U256>().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "3750000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            second_reward_assignment.amount,
            "750000".parse::<U256>().unwrap()
        );

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "1250000000000000000".parse::<U256>().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            fourth_reward_assignment.amount,
            "250000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse::<U256>().unwrap(); // 1 ether
        let reward_1 = Distributable {
            asset: Some(reward_token_1),
            amount: reward_amount_1,
            remaining: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse::<U256>().unwrap(); // 1 ether
        let reward_2 = Distributable {
            asset: Some(reward_token_2),
            amount: reward_amount_2,
            remaining: reward_amount_2,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward_1, reward_2],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(&mut db, ChainType::Evm, chain_id, pool_id, from, to, None).await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.asset.cmp(&b.asset)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            second_reward_assignment.amount,
            "1500000".parse::<U256>().unwrap()
        );

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            fourth_reward_assignment.amount,
            "500000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements_multiple_review()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Distributable {
            asset: Some(reward_token_1),
            amount: reward_amount_1,
            remaining: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Distributable {
            asset: Some(reward_token_2),
            amount: reward_amount_2,
            remaining: reward_amount_2,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward_1, reward_2],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 6);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.asset.cmp(&b.asset)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            first_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
        assert_eq!(
            first_recoverable_reward_assignment.asset.unwrap(),
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            second_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
        assert_eq!(
            second_recoverable_reward_assignment.asset.unwrap(),
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "500000".parse::<U256>().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "5625000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            second_reward_assignment.amount,
            "1125000".parse::<U256>().unwrap()
        );

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "1875000000000000000".parse::<U256>().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            fourth_reward_assignment.amount,
            "375000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Distributable {
            asset: Some(reward_token_1),
            amount: reward_amount_1,
            remaining: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Distributable {
            asset: Some(reward_token_2),
            amount: reward_amount_2,
            remaining: reward_amount_2,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward_1, reward_2],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.asset.cmp(&b.asset)
            } else {
                ordering
            }
        });
        assert_eq!(assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            first_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
        assert_eq!(
            first_recoverable_reward_assignment.asset.unwrap(),
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "10000000000000000000".parse::<U256>().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            second_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
        assert_eq!(
            second_recoverable_reward_assignment.asset.unwrap(),
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "2000000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, -0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Distributable {
            asset: Some(reward_token_1),
            amount: reward_amount_1,
            remaining: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Distributable {
            asset: Some(reward_token_2),
            amount: reward_amount_2,
            remaining: reward_amount_2,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward_1, reward_2],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(100.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.asset.cmp(&b.asset)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            first_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
        assert_eq!(
            first_recoverable_reward_assignment.asset.unwrap(),
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "10000000000000000000".parse::<U256>().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            second_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
        assert_eq!(
            second_recoverable_reward_assignment.asset.unwrap(),
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "2000000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Distributable {
            asset: Some(reward_token_1),
            amount: reward_amount_1,
            remaining: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Distributable {
            asset: Some(reward_token_2),
            amount: reward_amount_2,
            remaining: reward_amount_2,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward_1, reward_2],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(200.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.asset.cmp(&b.asset)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            second_reward_assignment.amount,
            "1500000".parse::<U256>().unwrap()
        );

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            fourth_reward_assignment.amount,
            "500000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Distributable {
            asset: Some(reward_token_1),
            amount: reward_amount_1,
            remaining: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Distributable {
            asset: Some(reward_token_2),
            amount: reward_amount_2,
            remaining: reward_amount_2,
        };

        let campaign = Campaign {
            id: B256::ZERO,
            from,
            to,
            distributables: vec![reward_1, reward_2],
            updated_at: Some(from),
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
                })),
            }),
        };

        let target = AmmPoolLiquidityTarget {
            dex: "amm".into(),
            amm: Amm::UniswapV3,
            pool: pool_id,
            tick: Some("0".parse().unwrap()),
            sqrt_price_x96: Some(U256::ZERO),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(250.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            target.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut distributor = Distributor::new(
            ChainType::Evm,
            campaign,
            target,
            distribution_period,
            [U256_1_000_000],
            BaseWeightedPositions::default(),
            Some(processed_kpi),
            None,
            None,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        distributor
            .process(Update {
                id: Bytes::new(),
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        let finalized = distributor.finalize().unwrap();
        let mut assignments = finalized.assignments;

        let kpi_measurement = finalized.kpi_measurement;

        assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.asset.cmp(&b.asset)
            } else {
                ordering
            }
        });

        assert_eq!(assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        let mut reward_assignments_iter = assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse::<U256>().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            second_reward_assignment.amount,
            "1500000".parse::<U256>().unwrap()
        );

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.asset.unwrap(), reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse::<U256>().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.asset.unwrap(), reward_token_2);
        assert_eq!(
            fourth_reward_assignment.amount,
            "500000".parse::<U256>().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.5);
    }
}
