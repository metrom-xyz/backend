use std::{collections::HashMap, sync::Arc};

use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    types::{BlockNumberAndTimestamp, address::Address, chain_type::ChainType},
    utils::{humanize_i256, humanize_u256},
};
use metrom_data_sources::{
    registry::DataSourcesRegistry,
    traits::liquity_v2::{LiquityV2DataSource, LiquityV2MintedDebtUpdateEvent},
};
use metrom_resolver_client::ResolverClient;

use crate::{
    db::Queryable,
    distributor::{Booster, Distributor},
    tasks::process::enforce_data_source_ready,
    types::{
        campaign::{Campaign, CampaignTarget, LiquityCollateralTarget, ProcessedCampaign},
        positions::{
            BasePosition, ConcentratedLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPosition,
            Positions,
        },
    },
    utils::{ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData},
};

#[allow(clippy::too_many_arguments)]
pub async fn process_liquity_v2_campaign(
    db: Arc<dyn Queryable>,
    chain_type: ChainType,
    chain_id: i32,
    resolver: Arc<ResolverClient>,
    data_sources_registry: Arc<DataSourcesRegistry>,
    liquidity_land_boosters: Arc<HashMap<String, Booster>>,
    campaign: Campaign,
    activation_block: Option<BlockNumberAndTimestamp>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    target: &LiquityCollateralTarget,
) -> anyhow::Result<ProcessedCampaign> {
    let data_source =
        data_sources_registry.try_get_liquity_v2(chain_type, chain_id, &campaign.brand)?;

    enforce_data_source_ready(data_source, to, "Liquity v2", &campaign.brand).await?;

    let collateral = resolver
        .resolve_liquity_v2_collaterals_in_chain_for_brand(
            chain_type,
            chain_id,
            campaign.brand.clone(),
            vec![target.collateral].into_iter().collect(),
        )
        .await
        .with_context(|| {
            format!(
                "Could not resolve Liquity v2 collateral for brand {} and address {}",
                campaign.brand, target.collateral
            )
        })?
        .remove(&target.collateral)
        .with_context(|| {
            format!(
                "Could not resolve Liquity v2 collateral for brand {} and address {}",
                campaign.brand, target.collateral
            )
        })?;

    let positions = if let Some(activation_block) = activation_block {
        let positions = if let CampaignTarget::LiquityV2Debt(_) = campaign.target {
            data_source
                .fetch_minted_debt_positions_at_block(activation_block.number, target.collateral)
                .await
                .with_context(|| {
                    format!(
                        "Could not fetch minted debt positions for collateral {} at block {}",
                        target.collateral, activation_block.number
                    )
                })?
        } else {
            data_source
                .fetch_stability_pool_positions_at_block(activation_block.number, target.collateral)
                .await
                .with_context(|| {
                    format!(
                        "Could not fetch stability pool positions for collateral {} at block {}",
                        target.collateral, activation_block.number
                    )
                })?
        };

        let (standalone_positions, tokenized_vault_positions) = positions.finalize();

        let mut out = Positions::<(), BasePosition>::default();

        for position in standalone_positions.into_iter() {
            let weight = humanize_u256(position.virtual_weight(), 18)?;

            out.insert_base_position(BasePosition {
                id: position.id.clone(),
                owner: position.owner,
                last_accrued_at: campaign.from,
                weight,
                minimum_weight: weight,
                tokenized_vault_id: position.tokenized_vault_id,
            });
        }

        for position in tokenized_vault_positions.into_iter() {
            out.insert_tokenized_vault_position(
                position.owner,
                campaign.from,
                None,
                None,
                position.shares,
                position.vault_id,
            )?;
        }

        out.update_tokenized_vault_weights(campaign.from, &())?;

        out
    } else {
        db.get_campaign_base_positions(campaign.chain_type, campaign.chain_id, campaign.id)
            .await
            .with_context(|| {
                format!(
                    "Could not get base positions for campaign with id {} in chain with id {}",
                    campaign.id, campaign.chain_id
                )
            })?
    };

    let booster = liquidity_land_boosters.get(&campaign.brand);
    let mut distributor =
        Distributor::<(), BasePosition>::from_base_positions(campaign, positions, booster, false);

    let usd_tvl = if let CampaignTarget::LiquityV2Debt(_) = distributor.campaign().target {
        fetch_and_process_debt_updates(data_source, from, to, target.collateral, &mut distributor)
            .await
            .context("Could not fetch and process the campaign's debt updates")?;

        collateral.minted_debt
    } else {
        fetch_and_process_stability_pool_updates(
            data_source,
            from,
            to,
            target.collateral,
            &mut distributor,
        )
        .await
        .context("Could not fetch and process the campaign's stability pool updates")?;

        collateral.stability_pool_debt
    };

    let finalized_bundle = distributor.finalize(to)?;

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

async fn fetch_and_process_debt_updates(
    liquity_v2_data_source: &dyn LiquityV2DataSource,
    from: NaiveDateTime,
    to: NaiveDateTime,
    collateral: Address,
    distributor: &mut Distributor<'_, (), BasePosition>,
) -> anyhow::Result<()> {
    let updates = liquity_v2_data_source
        .fetch_minted_debt_updates_in_range(from, to, collateral)
        .await
        .with_context(|| format!("Could not fetch debt updates in range {from} to {to}"))?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp)?;

        let (positions, _) = distributor.positions_with_data_mut();

        match update.event {
            LiquityV2MintedDebtUpdateEvent::DebtChange {
                position_id,
                owner,
                delta,
            } => {
                let delta = humanize_i256(delta, 18)
                    .context("Could not humanize debt update event's delta")?;

                match positions.base_position_by_id(&position_id) {
                    Some(position) => {
                        let previous_weight = position.weight;

                        position.weight += delta;
                        position.weight = position.weight.max(0.0);

                        if previous_weight == 0.0 && position.weight > 0.0 {
                            // the position is now ready to accrue points
                            // again, let's reset every counter
                            position.minimum_weight = position.weight;
                            position.last_accrued_at = update.timestamp;
                        } else if position.weight < position.minimum_weight {
                            position.minimum_weight = position.weight;
                        }
                    }
                    None => {
                        if delta <= 0.0 {
                            anyhow::bail!(
                                "Negative debt position created for owner {owner} ({delta} removed)"
                            );
                        }

                        positions.insert_base_position(BasePosition {
                            id: position_id,
                            owner,
                            last_accrued_at: update.timestamp,
                            weight: delta,
                            minimum_weight: delta,
                            tokenized_vault_id: None,
                        });
                    }
                };
            }
            LiquityV2MintedDebtUpdateEvent::TroveTransfer { position_id, to } => {
                if let Some(position) = positions.base_position_by_id(&position_id) {
                    position.owner = to;
                }
            }
        }
    }

    Ok(())
}

async fn fetch_and_process_stability_pool_updates(
    data_source: &dyn LiquityV2DataSource,
    from: NaiveDateTime,
    to: NaiveDateTime,
    collateral: Address,
    distributor: &mut Distributor<'_, (), BasePosition>,
) -> anyhow::Result<()> {
    let updates = data_source
        .fetch_stability_pool_updates_in_range(from, to, collateral)
        .await
        .with_context(|| {
            format!("Could not fetch stability pool updates in range {from} to {to}")
        })?;

    for update in updates.into_iter() {
        distributor.distribute_points(update.timestamp)?;

        let delta = humanize_i256(update.event.delta, 18)
            .context("Could not humanize debt update event's delta")?;

        let (positions, _) = distributor.positions_with_data_mut();

        match positions.base_position_by_id(&update.event.position_id) {
            Some(position) => {
                let previous_weight = position.weight;

                position.weight += delta;
                position.weight = position.weight.max(0.0);

                if previous_weight == 0.0 && position.weight > 0.0 {
                    // the position is now ready to accrue points
                    // again, let's reset every counter
                    position.minimum_weight = position.weight;
                    position.last_accrued_at = update.timestamp;
                } else if position.weight < position.minimum_weight {
                    position.minimum_weight = position.weight;
                }
            }
            None => {
                if delta <= 0.0 {
                    anyhow::bail!(
                        "Negative debt position created for owner {} ({} removed)",
                        update.event.owner,
                        delta
                    );
                }

                positions.insert_base_position(BasePosition {
                    id: update.event.position_id,
                    owner: update.event.owner,
                    last_accrued_at: update.timestamp,
                    weight: delta,
                    minimum_weight: delta,
                    tokenized_vault_id: None,
                });
            }
        };
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use alloy::{
        hex::ToHexExt,
        primitives::{Bytes, U256, bytes, utils::parse_units},
    };
    use metrom_data_sources::traits::{
        Update,
        liquity_v2::{LiquityV2StabilityPoolUpdateEvent, MockLiquityV2},
    };
    use metrom_resolver_client::LiquityV2Collateral;
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

    use crate::timestamp;

    use super::*;

    enum MockedUpdates {
        LiquityV2Debt(Vec<Update<LiquityV2MintedDebtUpdateEvent>>),
        LiquityV2StabilityPool(Vec<Update<LiquityV2StabilityPoolUpdateEvent>>),
    }

    macro_rules! test_scenario {
        ({
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                target: $campaign_target:expr,
                interval_seconds: $campaign_interval_seconds:expr,
                multiplier: $campaign_multiplier:expr
            },
            positions: [$({
                id: $position_id:expr,
                owner: $position_owner:expr,
                weight: $position_weight:expr,
                minimum_weight: $position_minimum_weight:expr
            }),*],
            updates: $updates:expr,
            liquidity_land_multiplier: $liquidity_land_multiplier:expr,
            liquidity_land_positions: [$({
                address: $liquidity_land_position_address:expr,
                date: $liquidity_land_position_date:expr
            }),*],
            distributions: [$({
                account: $distribution_account_assertion:expr,
                amount: $distribution_amount_assertion:expr
            }),*]
        }) => {
            let chain_type = metrom_commons::types::chain_type::ChainType::Evm;
            let chain_id = 1;
            let campaign_id = 1;
            let from = chrono::DateTime::from_timestamp($campaign_from, 0).unwrap().naive_utc();
            let to = chrono::DateTime::from_timestamp($campaign_to, 0).unwrap().naive_utc();

            #[allow(unused_mut)]
            let mut positions = Positions::<(), BasePosition>::default();
            $(
                positions.insert_base_position(BasePosition {
                    id: $position_id,
                    owner: $position_owner,
                    last_accrued_at: chrono::DateTime::from_timestamp($campaign_from, 0).unwrap().naive_utc(),
                    weight: $position_weight,
                    minimum_weight: $position_minimum_weight,
                    tokenized_vault_id: None,
                });
            )*

            let mut db = crate::db::MockQueryable::default();
            db.expect_get_campaign_base_positions()
                .times(1)
                .withf(move |arg_chain_type, arg_chain_id, arg_campaign_id| {
                    assert_eq!(*arg_chain_type, chain_type);
                    assert_eq!(*arg_chain_id, chain_id);
                    assert_eq!(*arg_campaign_id, campaign_id);
                    true
                })
                .return_once(move |_, _, _| Ok(positions));

            let collateral = Address::ZERO_B160;
            let brand: String = "foo".into();

            let brand_key = brand.clone();
            let collateral_key = collateral.encode_hex_with_prefix();
            let mock_server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(200).set_body_json(&json!({
                    "evm": {
                        "1": {
                            brand_key: {
                                collateral_key: LiquityV2Collateral {
                                    decimals: 18,
                                    symbol: "FOO".into(),
                                    name: "Foo".into(),
                                    tvl: U256::ONE,
                                    usd_tvl: 1.0,
                                    usd_price: 1.0,
                                    minted_debt: 1.0,
                                    stability_pool_debt: 1.0,
                                }
                            }
                        }
                    }
                })))
                .mount(&mock_server)
                .await;

            let mocked_resolver = ResolverClient::new(mock_server.uri(), std::time::Duration::from_secs(10)).unwrap();

            let mut liquity_v2_data_source = MockLiquityV2::default();
            liquity_v2_data_source.expect_ready()
                .times(1)
                .return_once(move |_| Ok(true));

            #[allow(unused)]
            let mut liquidity_land_booster = Booster {
                positions: HashMap::new(),
                multiplier: $liquidity_land_multiplier,
            };
            $(
                liquidity_land_booster
                    .positions
                    .insert($liquidity_land_position_address, $liquidity_land_position_date);
            )*

            let mut liquidity_land_boosters = HashMap::new();
            liquidity_land_boosters.insert(brand.clone(), liquidity_land_booster);

            match $updates {
                MockedUpdates::LiquityV2Debt(updates) => {
                    liquity_v2_data_source.expect_fetch_minted_debt_updates_in_range()
                        .withf(move |arg_from, arg_to, arg_collateral| {
                            assert_eq!(*arg_from, from);
                            assert_eq!(*arg_to, to);
                            assert_eq!(*arg_collateral, $campaign_target);
                            true
                        })
                        .return_once(move |_, _, _| Ok(updates));
                }
                MockedUpdates::LiquityV2StabilityPool(updates) => {
                    liquity_v2_data_source.expect_fetch_stability_pool_updates_in_range()
                        .withf(move |arg_from, arg_to, arg_collateral| {
                            assert_eq!(*arg_from, from);
                            assert_eq!(*arg_to, to);
                            assert_eq!(*arg_collateral, $campaign_target);
                            true
                        })
                        .return_once(move |_, _, _| Ok(updates));
                }
            };

            let mut liquity_v2s: HashMap<ChainType, HashMap<i32, HashMap<String, Box<dyn LiquityV2DataSource>>>> = HashMap::new();
            liquity_v2s.entry(chain_type).or_default().entry(chain_id).or_default().insert(brand.clone(), Box::new(liquity_v2_data_source));
            let data_sources_registry = DataSourcesRegistry::new(
                HashMap::new(),
                HashMap::new(),
                liquity_v2s,
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
            );

            let mut processed = process_liquity_v2_campaign(
                Arc::new(db),
                chain_type,
                chain_id,
                Arc::new(mocked_resolver),
                Arc::new(data_sources_registry),
                Arc::new(liquidity_land_boosters),
                Campaign {
                    chain_type,
                    chain_id,
                    id: campaign_id,
                    brand,
                    from,
                    to,
                    updated_at: Some(chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc()),
                    target: match $updates {
                        MockedUpdates::LiquityV2Debt(_) => CampaignTarget::LiquityV2Debt(LiquityCollateralTarget { collateral: $campaign_target }),
                        MockedUpdates::LiquityV2StabilityPool(_) => CampaignTarget::LiquityV2StabilityPool(LiquityCollateralTarget { collateral: $campaign_target }),
                    },
                    interval_seconds: $campaign_interval_seconds,
                    multiplier: $campaign_multiplier,
                },
                None,
                from,
                to,
                &LiquityCollateralTarget { collateral }
            )
            .await
            .unwrap();

            let expected_distributions: Vec<(Address, f64)> =
                vec![$(($distribution_account_assertion, $distribution_amount_assertion)),*];

            if expected_distributions.is_empty() {
                assert!(processed.point_distributions.is_empty());
            } else {
                for (account, amount) in expected_distributions.into_iter() {
                    assert_eq!(processed.point_distributions.remove(&account).unwrap(), amount);
                }
            }
        };
    }

    #[tokio::test]
    async fn test_single_position_debt_no_updates() {
        let position_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(vec![]),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(vec![]),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 2000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(vec![]),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 4000.0 }]
        });
    }

    #[tokio::test]
    async fn test_single_position_stability_pool_no_updates() {
        let position_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2StabilityPool(vec![]),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2StabilityPool(vec![]),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 2000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2StabilityPool(vec![]),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 4000.0 }]
        });
    }

    #[tokio::test]
    async fn test_single_position_debt_with_updates() {
        let position_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(
                vec![
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(3),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("-500", 18).unwrap().into()
                        }
                    }
                ]
            ),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 500.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(
                vec![
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(3),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("-500", 18).unwrap().into()
                        }
                    }
                ]
            ),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(
                vec![
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(3),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("500", 18).unwrap().into()
                        }
                    }
                ]
            ),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(
                vec![
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(3),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("500", 18).unwrap().into()
                        }
                    }
                ]
            ),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 2500.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(
                vec![
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(3),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("-500", 18).unwrap().into()
                        }
                    },
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(7),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("-500", 18).unwrap().into()
                        }
                    }
                ]
            ),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 500.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [],
            updates: MockedUpdates::LiquityV2Debt(
                vec![
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(7),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("500", 18).unwrap().into()
                        }
                    }
                ]
            ),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: []
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [],
            updates: MockedUpdates::LiquityV2Debt(
                vec![
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(5),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("500", 18).unwrap().into()
                        }
                    }
                ]
            ),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 500.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(
                vec![
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(3),
                        event: LiquityV2MintedDebtUpdateEvent::TroveTransfer {
                            position_id: bytes!("0x01"),
                            to: Address::ZERO_B160
                        }
                    }
                ]
            ),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: []
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(
                vec![
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(3),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("-1000", 18).unwrap().into()
                        }
                    },
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(14),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("100", 18).unwrap().into()
                        }
                    }
                ]
            ),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [{ account: position_owner, amount: 100.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [{
                id: bytes!("0x01"),
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: MockedUpdates::LiquityV2Debt(
                vec![
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(3),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("-1000", 18).unwrap().into()
                        }
                    },
                    Update {
                        id: Bytes::new(),
                        timestamp: timestamp!(16),
                        event: LiquityV2MintedDebtUpdateEvent::DebtChange {
                            position_id: bytes!("0x01"),
                            owner: position_owner,
                            delta: parse_units("100", 18).unwrap().into()
                        }
                    }
                ]
            ),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: []
        });
    }

    #[tokio::test]
    async fn test_multiple_position_debt_no_update() {
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [
                {
                    id: bytes!("0x01"),
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    id: bytes!("0x02"),
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: MockedUpdates::LiquityV2Debt(vec![]),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [
                { account: first_owner, amount: 1000.0 },
                { account: second_owner, amount: 500.0 }
            ]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [
                {
                    id: bytes!("0x01"),
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    id: bytes!("0x02"),
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: MockedUpdates::LiquityV2Debt(vec![]),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [
                { account: first_owner, amount: 2000.0 },
                { account: second_owner, amount: 1000.0 }
            ]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [
                {
                    id: bytes!("0x01"),
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    id: bytes!("0x02"),
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: MockedUpdates::LiquityV2Debt(vec![]),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [
                { account: first_owner, amount: 4000.0 },
                { account: second_owner, amount: 2000.0 }
            ]
        });
    }

    #[tokio::test]
    async fn test_multiple_position_debt_with_updates() {
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [
                {
                    id: bytes!("0x01"),
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    id: bytes!("0x02"),
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: MockedUpdates::LiquityV2Debt(vec![
                Update {
                    id: Bytes::new(),
                    timestamp: timestamp!(7),
                    event: LiquityV2MintedDebtUpdateEvent::TroveTransfer {
                        position_id: bytes!("0x02"),
                        to: first_owner,
                    }
                }
            ]),
            liquidity_land_multiplier: 1.0,
            liquidity_land_positions: [],
            distributions: [
                { account: first_owner, amount: 2500.0 },
                { account: second_owner, amount: 500.0 }
            ]
        });
    }

    #[tokio::test]
    async fn test_multiple_position_debt_with_updates_and_liquidity_land_boost() {
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [
                {
                    id: bytes!("0x01"),
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    id: bytes!("0x02"),
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: MockedUpdates::LiquityV2Debt(vec![]),
            liquidity_land_multiplier: 1.5,
            liquidity_land_positions: [
                { address: first_owner, date: timestamp!(6) }
            ],
            distributions: [
                { account: first_owner, amount: 2500.0 },
                { account: second_owner, amount: 1000.0 }
            ]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                target: Address::ZERO_B160,
                interval_seconds: 5,
                multiplier: 1.0
            },
            positions: [
                {
                    id: bytes!("0x01"),
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    id: bytes!("0x02"),
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: MockedUpdates::LiquityV2Debt(vec![]),
            liquidity_land_multiplier: 3.0,
            liquidity_land_positions: [
                { address: second_owner, date: timestamp!(6) }
            ],
            distributions: [
                { account: first_owner, amount: 2000.0 },
                { account: second_owner, amount: 2000.0 }
            ]
        });
    }
}
