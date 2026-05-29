use std::{collections::HashMap, sync::Arc};

use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, amm_pool_id::AmmPoolId};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;

use crate::{
    db::Queryable,
    distributor::Distributor,
    tasks::process::enforce_data_source_ready,
    types::{
        campaign::{Campaign, ProcessedCampaign},
        positions::{
            BasePosition, ConcentratedLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPosition,
            Positions,
        },
    },
    utils::{ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData},
};

#[allow(clippy::too_many_arguments)]
pub async fn process_amm_pool_net_swap_volume_campaign(
    db: Arc<dyn Queryable>,
    data_sources_registry: Arc<DataSourcesRegistry>,
    _resolver_client: Arc<ResolverClient>,
    campaign: Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    target_pool_id: AmmPoolId,
    target_token_address: Address,
    target_token_decimals: i32,
) -> anyhow::Result<ProcessedCampaign> {
    // TODO: reenable this one
    // let usd_tvl = resolver_client
    //     .resolve_amm_pool_with_tvl(
    //         campaign.chain_type,
    //         campaign.chain_id,
    //         target_pool_id
    //     )
    //     .await
    //     .with_context(|| format!(
    //         "Could not resolve AMM pool with TVL for address {} in chain with type {} and id {}",
    //         target_pool_id,
    //         campaign.chain_type,
    //         campaign.chain_id
    //     ))?
    //     .usd_tvl;

    let target_token_usd_price = resolved_token_prices
        .get(&target_token_address)
        .with_context(|| {
            format!("Could not get USD price for target token with address {target_token_address}")
        })?;

    let data_source = data_sources_registry.try_get_swaps_dex(
        campaign.chain_type,
        campaign.chain_id,
        target_pool_id,
    )?;

    enforce_data_source_ready(
        data_source,
        to,
        "AMM pool net swap volume",
        &target_pool_id.to_string(),
    )
    .await?;

    let campaign_chain_type = campaign.chain_type;
    let campaign_chain_id = campaign.chain_id;
    let campaign_id = campaign.id;

    let mut distributor = Distributor::from_base_positions(
        campaign,
        db.get_campaign_base_positions(campaign_chain_type, campaign_chain_id, campaign_id)
            .await?,
        None,
        true,
    );

    let swaps = data_source
        .fetch_swaps_in_range(from, to, target_token_decimals)
        .await?;

    for swap in swaps.into_iter() {
        distributor.distribute_points(swap.timestamp)?;

        let (positions, _) = distributor.positions_with_data_mut();

        let volume_delta = swap.event.token_delta * target_token_usd_price;

        if let Some(position) = positions.base_position_by_id(&swap.event.from.into()) {
            position.weight += volume_delta;
            position.minimum_weight += volume_delta;
        } else {
            positions.insert_base_position(BasePosition {
                id: swap.event.from.into(),
                owner: swap.event.from,
                last_accrued_at: swap.timestamp,
                weight: volume_delta,
                minimum_weight: volume_delta,
                tokenized_vault_id: None,
            });
        }
    }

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
        usd_tvl: 0.0,
    })
}

#[cfg(test)]
mod test {
    use super::*;

    use crate::{
        timestamp,
        types::campaign::{AmmPoolNetSwapVolumeTarget, CampaignTarget},
    };

    use alloy::{hex::ToHexExt, primitives::Bytes};
    use metrom_commons::types::{amm::Amm, amm_pool_liquidity_type::AmmPoolLiquidityType};
    use metrom_data_sources::{
        registry::DexesDataSourcesRegistry,
        traits::{
            Update,
            amm::{AmmPoolSwap, MockSwapsAmm},
        },
    };
    use metrom_resolver_client::{AmmPoolWithTvl, TokenWithAddress};
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

    macro_rules! test_scenario {
        ({
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                interval_seconds: $campaign_interval_seconds:expr,
                multiplier: $campaign_multiplier:expr,
                target_token_address: $campaign_target_token_address:expr
            },
            positions: [$({
                owner: $position_owner:expr,
                weight: $position_weight:expr,
                minimum_weight: $position_minimum_weight:expr
            }),*],
            updates: [$($update:expr),*],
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

            let mut positions = Positions::<(), BasePosition>::default();
            $(
                let id = alloy::primitives::B256::random().0;
                positions.insert_base_position(BasePosition {
                    id: id.into(),
                    owner: $position_owner,
                    last_accrued_at: chrono::DateTime::from_timestamp($campaign_from, 0).unwrap().naive_utc(),
                    weight: $position_weight,
                    minimum_weight: $position_minimum_weight,
                    tokenized_vault_id: None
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

            let mut data_source = MockSwapsAmm::default();
            data_source.expect_ready().times(1).return_once(move |_| Ok(true));
            data_source.expect_fetch_swaps_in_range()
                .times(1)
                .withf(move |arg_from, arg_to, _| {
                    assert_eq!(*arg_from, from);
                    assert_eq!(*arg_to, to);
                    true
                })
                .return_once(move |_, _, _| Ok(vec![$($update),*]));

            let pool_id: AmmPoolId = Address::random().into();

            let mut dexes_in_chain = DexesDataSourcesRegistry::default();
            dexes_in_chain.swaps.insert(pool_id, Box::new(data_source));

            let mut dexes: HashMap<metrom_commons::types::chain_type::ChainType, HashMap<i32, DexesDataSourcesRegistry>> = HashMap::new();
            dexes.entry(chain_type).or_default().insert(chain_id, dexes_in_chain);

            let data_sources_registry = DataSourcesRegistry::new(
                HashMap::new(),
                dexes,
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
            );

            let pool_id_key = pool_id.encode_hex_with_prefix();
            let mock_server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(200).set_body_json(&json!({
                    "evm": {
                        "1": {
                            pool_id_key: AmmPoolWithTvl {
                                dex: "foo".into(),
                                amm: Amm::UniswapV3,
                                liquidity_type: AmmPoolLiquidityType::Concentrated,
                                tokens: vec![TokenWithAddress {
                                    address: Address::ZERO_B160,
                                    symbol: "BAR".into(),
                                    name: "Bar".into(),
                                    decimals: 18,
                                    extension: None,
                                }],
                                usd_tvl: 10.0,
                                fee: None,
                            }
                        }
                    }
                })))
                .mount(&mock_server)
                .await;

            let mocked_resolver = ResolverClient::new(mock_server.uri(), std::time::Duration::from_secs(10)).unwrap();

            let mut resolved_token_prices = HashMap::new();
            resolved_token_prices.insert($campaign_target_token_address, 1.0);

            #[allow(unused_mut)]
            let mut _processed_campaign = process_amm_pool_net_swap_volume_campaign(
                Arc::new(db),
                Arc::new(data_sources_registry),
                Arc::new(mocked_resolver),
                Campaign {
                    chain_type,
                    chain_id,
                    id: campaign_id,
                    brand: "foo".into(),
                    from,
                    to,
                    updated_at: Some(chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc()),
                    target: CampaignTarget::AmmPoolNetSwapVolume(AmmPoolNetSwapVolumeTarget {
                        pool_id,
                        token_address: $campaign_target_token_address,
                        token_decimals: 18
                    }),
                    interval_seconds: $campaign_interval_seconds,
                    multiplier: $campaign_multiplier,
                },
                Arc::new(resolved_token_prices),
                from,
                to,
                pool_id,
                $campaign_target_token_address,
                18
            )
            .await
            .unwrap();

            $(
                assert_eq!(
                    _processed_campaign.point_distributions.remove(&$distribution_account_assertion).unwrap(),
                    $distribution_amount_assertion
                );
            )*
        };
    }

    #[tokio::test]
    async fn test_single_position() {
        let position_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: Address::ZERO_B160
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: Address::ZERO_B160
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: Address::ZERO_B160
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0
            }],
            updates: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        let target_token_address = Address::random();
        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: target_token_address
            },
            positions: [{
                owner: position_owner,
                weight: 0.0,
                minimum_weight: 0.0
            }],
            updates: [
                Update {
                    id: Bytes::new(),
                    timestamp: timestamp!(0),
                    event: AmmPoolSwap {
                        from: position_owner,
                        token_delta: 10.0
                    }
                },
                Update {
                    id: Bytes::new(),
                    timestamp: timestamp!(5),
                    event: AmmPoolSwap {
                        from: position_owner,
                        token_delta: 20.0
                    }
                }
            ],
            distributions: [{ account: position_owner, amount: 30.0 }]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: target_token_address
            },
            positions: [{
                owner: position_owner,
                weight: 0.0,
                minimum_weight: 0.0
            }],
            updates: [
                Update {
                    id: Bytes::new(),
                    timestamp: timestamp!(0),
                    event: AmmPoolSwap {
                        from: position_owner,
                        token_delta: -10.0
                    }
                },
                Update {
                    id: Bytes::new(),
                    timestamp: timestamp!(5),
                    event: AmmPoolSwap {
                        from: position_owner,
                        token_delta: -20.0
                    }
                }
            ],
            distributions: []

        });
    }

    #[tokio::test]
    async fn test_multiple_position() {
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_scenario!({
            campaign: {
                from: 0,
                to: 7,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: Address::ZERO_B160
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 1000.0 },
                { account: second_owner, amount: 500.0 }
            ]
        });

        test_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0,
                target_token_address: Address::ZERO_B160
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 1000.0 },
                { account: second_owner, amount: 500.0 }
            ]
        });
    }
}
