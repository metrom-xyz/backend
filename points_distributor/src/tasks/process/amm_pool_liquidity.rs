mod concentrated_liquidity;
mod full_range_liquidity;
mod mixed_liquidity;

use std::{collections::HashMap, sync::Arc};

use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{BlockNumberAndTimestamp, address::Address, amm_pool_id::AmmPoolId};
use metrom_data_sources::{
    registry::DataSourcesRegistry,
    traits::amm::full_range_liquidity::FullRangeLiquidityProcessableAmmDataSource,
};
use metrom_points_commons::SupportedAmm;
use metrom_resolver_client::ResolverClient;

use crate::{
    db::Queryable,
    tasks::process::amm_pool_liquidity::{
        concentrated_liquidity::process_concentrated_amm_pool_liquidity_campaign,
        full_range_liquidity::process_full_range_amm_pool_liquidity_campaign,
        mixed_liquidity::process_mixed_amm_pool_liquidity_campaign,
    },
    types::campaign::{Campaign, PriceRange, ProcessedCampaign},
};

#[allow(clippy::too_many_arguments)]
pub async fn process_amm_pool_liquidity_campaign(
    db: Arc<dyn Queryable>,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    curves_registry: Arc<HashMap<String, Box<dyn FullRangeLiquidityProcessableAmmDataSource>>>,
    campaign: Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    activation_block: Option<BlockNumberAndTimestamp>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    amm: SupportedAmm,
    dex: &String,
    pool_id: AmmPoolId,
    invert_tokens: bool,
    weight_target_token: Option<Address>,
    price_range: Option<PriceRange>,
) -> anyhow::Result<ProcessedCampaign> {
    match amm {
        SupportedAmm::Croc | SupportedAmm::UniswapV3 => {
            process_concentrated_amm_pool_liquidity_campaign(
                db.clone(),
                resolver_client,
                data_sources_registry
                    .try_get_concentrated_liquidity_processable_dex(
                        campaign.chain_type,
                        campaign.chain_id,
                        dex,
                    )
                    .with_context(|| format!("No Croc subgraph client for dex {dex}"))?,
                campaign,
                resolved_token_prices,
                activation_block,
                from,
                to,
                dex,
                amm,
                pool_id,
                invert_tokens,
                weight_target_token,
                price_range,
            )
            .await
        }
        SupportedAmm::Curve | SupportedAmm::Lithos | SupportedAmm::BalancerV3 => {
            let data_source = if amm == SupportedAmm::Curve {
                curves_registry
                    .get(dex)
                    .with_context(|| format!("No subgraph client for dex {dex}"))?
                    .as_ref()
            } else {
                data_sources_registry.try_get_full_range_liquidity_processable_dex(
                    campaign.chain_type,
                    campaign.chain_id,
                    dex,
                )?
            };

            process_full_range_amm_pool_liquidity_campaign(
                db.clone(),
                data_source,
                campaign,
                resolver_client.clone(),
                resolved_token_prices,
                activation_block,
                from,
                to,
                dex,
                pool_id,
                weight_target_token,
            )
            .await
        }
        SupportedAmm::Nuri | SupportedAmm::Velodrome => {
            process_mixed_amm_pool_liquidity_campaign(
                db.clone(),
                resolver_client,
                data_sources_registry
                    .try_get_mixed_liquidity_processable_dex(
                        campaign.chain_type,
                        campaign.chain_id,
                        dex,
                    )
                    .with_context(|| format!("No mixed subgraph client for dex {dex}"))?,
                campaign,
                resolved_token_prices,
                activation_block,
                from,
                to,
                dex,
                amm,
                pool_id,
                invert_tokens,
                weight_target_token,
                price_range,
            )
            .await
        }
    }
}

#[cfg(test)]
mod test {
    use alloy::{
        hex::ToHexExt,
        primitives::{Bytes, U256},
    };
    use metrom_commons::types::{amm::Amm, amm_pool_liquidity_type::AmmPoolLiquidityType};
    use metrom_resolver_client::{AmmPoolWithTvl, TokenWithAddress};
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

    use super::*;

    use metrom_data_sources::{
        registry::{DexesDataSourcesRegistry, ProcessableDexesDataSourcesRegistry},
        traits::amm::concentrated_liquidity::{
            ConcentratedLiquidityAmmPool, MockConcentratedLiquidityAmm, TokenAddressWithDecimals,
        },
    };

    use crate::types::{
        campaign::{AmmPoolLiquidityTarget, CampaignTarget},
        positions::{BasePosition, ConcentratedLiquidityAmmPoolPosition, Positions},
    };

    macro_rules! test_concentrated_liquidity_scenario {
        ({
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                interval_seconds: $campaign_interval_seconds:expr,
                multiplier: $campaign_multiplier:expr,
                price_range: $campaign_price_range:expr
            },
            amm_pool: {
                token0: {
                    address: $amm_pool_token0_address:expr,
                    decimals: $amm_pool_token0_decimals:expr
                },
                token1: {
                    address: $amm_pool_token1_address:expr,
                    decimals: $amm_pool_token1_decimals:expr
                },
                tick: $amm_pool_tick:expr,
                sqrt_price_x96: $amm_pool_sqrt_price_x96:expr
            },
            positions: [$({
                owner: $position_owner:expr,
                weight: $position_weight:expr,
                minimum_weight: $position_minimum_weight:expr,
                lower_tick: $position_lower_tick:expr,
                upper_tick: $position_upper_tick:expr,
                liquidity: $position_liquidity:expr,
                tokenized_vault_id: $position_tokenized_vault_id:expr
            }),*],
            tokenized_vault_positions: [$({
                owner: $tokenized_vault_position_owner:expr,
                weight: $tokenized_vault_position_weight:expr,
                minimum_weight: $tokenized_vault_position_minimum_weight:expr,
                liquidity: $tokenized_vault_position_liquidity:expr,
                tokenized_vault_id: $tokenized_vault_position_tokenized_vault_id:expr,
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

            let mut positions = Positions::<
                crate::utils::ConcentratedAmmPoolPositionWeightData,
                ConcentratedLiquidityAmmPoolPosition
            >::default();
            $(
                let id = alloy::primitives::B256::random().0;
                positions.insert_base_position(ConcentratedLiquidityAmmPoolPosition {
                    base: BasePosition {
                        id: id.into(),
                        owner: $position_owner,
                        last_accrued_at: from,
                        weight: $position_weight,
                        minimum_weight: $position_minimum_weight,
                        tokenized_vault_id: $position_tokenized_vault_id
                    },
                    lower_tick: $position_lower_tick,
                    upper_tick: $position_upper_tick,
                    liquidity: $position_liquidity
                });
            )*
            $(
                positions.insert_tokenized_vault_position(
                    $tokenized_vault_position_owner,
                    from,
                    None,
                    None,
                    $tokenized_vault_position_liquidity,
                    $tokenized_vault_position_tokenized_vault_id
                ).unwrap();
            )*

            let token0_address = $amm_pool_token0_address;
            let token1_address = $amm_pool_token1_address;

            let amm_pool = ConcentratedLiquidityAmmPool {
                token0: TokenAddressWithDecimals {
                    address: token0_address,
                    decimals: $amm_pool_token0_decimals,
                },
                token1: TokenAddressWithDecimals {
                    address: token1_address,
                    decimals: $amm_pool_token1_decimals,
                },
                tick: $amm_pool_tick,
                sqrt_price_x96: $amm_pool_sqrt_price_x96,
            };

            let invert_tokens = false;
            let weight_target_token = None;

            let mut resolved_token_prices = HashMap::new();
            resolved_token_prices.insert(token0_address, 1.0);
            resolved_token_prices.insert(token1_address, 1.0);
            let resolved_token_prices = Arc::new(resolved_token_prices);

            let data = crate::utils::ConcentratedAmmPoolPositionWeightData {
                amm: SupportedAmm::UniswapV3,
                amm_pool: amm_pool.clone(),
                invert_tokens,
                weight_target_token,
                resolved_token_prices: resolved_token_prices.clone(),
                price_range: $campaign_price_range,
            };

            positions.update_tokenized_vault_weights(from, &data).unwrap();

            let mut db = crate::db::MockQueryable::default();
            db.expect_get_campaign_concentrated_liquidity_amm_pool_and_positions()
                .times(1)
                .withf(move |arg_chain_type, arg_chain_id, arg_campaign_id| {
                    assert_eq!(*arg_chain_type, chain_type);
                    assert_eq!(*arg_chain_id, chain_id);
                    assert_eq!(*arg_campaign_id, campaign_id);
                    true
                })
                .return_once(move |_, _, _| Ok(Some((amm_pool, positions))));

            let mut data_source = MockConcentratedLiquidityAmm::default();
            data_source.expect_ready()
                .times(1)
                .return_once(move |_,| Ok(true));
            data_source.expect_supports_fetch_concentrated_updates_in_range()
                .times(1)
                .return_once(move || true);
            data_source.expect_fetch_concentrated_updates_in_range()
                .times(1)
                .withf(move |_, arg_from, arg_to| {
                    assert_eq!(*arg_from, from);
                    assert_eq!(*arg_to, to);
                    true
                    })
                    .return_once(move |_, _, _| Ok(vec![$($update),*]));

            let amm = SupportedAmm::Croc;
            let dex: String = "foo".into();
            let pool_id: AmmPoolId = Address::random().into();

            let mut processable_dexes = ProcessableDexesDataSourcesRegistry::default();
            processable_dexes.concentrated_liquidity.insert(dex.clone(), Box::new(data_source));

            let mut dexes_in_chain = DexesDataSourcesRegistry::default();
            dexes_in_chain.processable = processable_dexes;

            let mut dexes: HashMap<metrom_commons::types::chain_type::ChainType, HashMap<i32, DexesDataSourcesRegistry>> = HashMap::new();
            dexes.entry(chain_type).or_default().insert(chain_id, dexes_in_chain);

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

            let mut processed = process_amm_pool_liquidity_campaign(
                Arc::new(db),
                Arc::new(data_sources_registry),
                Arc::new(mocked_resolver),
                Arc::new(HashMap::new()),
                Campaign {
                    chain_type,
                    chain_id,
                    id: campaign_id,
                    brand: "foo".into(),
                    from,
                    to,
                    updated_at: Some(chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc()),
                    target: CampaignTarget::AmmPoolLiquidity(AmmPoolLiquidityTarget {
                        dex: dex.clone(),
                        amm,
                        pool_id,
                        invert_tokens,
                        weight_target_token,
                        weight_target_token0: None,
                        price_range: $campaign_price_range
                    }),
                    interval_seconds: $campaign_interval_seconds,
                    multiplier: $campaign_multiplier,
                },
                resolved_token_prices,
                None,
                from,
                to,
                amm,
                &dex,
                pool_id,
                invert_tokens,
                weight_target_token,
                $campaign_price_range
            )
            .await
            .unwrap();

            $(
                assert_eq!(
                    processed.point_distributions.remove(&$distribution_account_assertion).unwrap(),
                    $distribution_amount_assertion
                );
            )*
        };
    }

    #[tokio::test]
    async fn test_single_position() {
        let position_owner = Address::random();

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 7,
                interval_seconds: 5,
                multiplier: 1.0,
                price_range: None
            },
            amm_pool: {
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: U256::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO,
                tokenized_vault_id: None
            }],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [{ account: position_owner, amount: 1000.0 }]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0,
                price_range: None
            },
            amm_pool: {
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: U256::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO,
                tokenized_vault_id: None
            }],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [{ account: position_owner, amount: 2000.0 }]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0,
                price_range: None
            },
            amm_pool: {
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: U256::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO,
                tokenized_vault_id: None
            }],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [{ account: position_owner, amount: 4000.0 }]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0,
                price_range: Some(PriceRange { from: -10, to: 10 })
            },
            amm_pool: {
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: U256::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -5,
                upper_tick: 5,
                liquidity: U256::ZERO,
                tokenized_vault_id: None
            }],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [{ account: position_owner, amount: 4000.0 }]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0,
                price_range: Some(PriceRange { from: -5, to: 5 })
            },
            amm_pool: {
                token0: {
                    address: Address::random(),
                    decimals: 18
                },
                token1: {
                    address: Address::random(),
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: U256::ZERO
            },
            positions: [{
                owner: position_owner,
                weight: 1000.0,
                minimum_weight: 1000.0,
                lower_tick: -10,
                upper_tick: 10,
                liquidity: U256::ZERO,
                tokenized_vault_id: None
            }],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [{ account: position_owner, amount: 2000.0 }]
        });
    }

    #[tokio::test]
    async fn test_multiple_positions() {
        let t0_address = Address::random();
        let t1_address = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();
        let third_owner = Address::random();
        let fourth_owner = Address::random();

        let tokenized_vault_id = Bytes::from_static(&[1]);

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 7,
                interval_seconds: 5,
                multiplier: 1.0,
                price_range: None
            },
            amm_pool: {
                token0: {
                    address: t0_address,
                    decimals: 18
                },
                token1: {
                    address: t1_address,
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: "79228162514264337593543950336".parse().unwrap()
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: "10000000".parse().unwrap(),
                    tokenized_vault_id: None
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: "10000000".parse().unwrap(),
                    tokenized_vault_id: None
                }
            ],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [
                { account: first_owner, amount: 1000.0 },
                { account: second_owner, amount: 500.0 }
            ]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 10,
                interval_seconds: 5,
                multiplier: 1.0,
                price_range: None
            },
            amm_pool: {
                token0: {
                    address: t0_address,
                    decimals: 18
                },
                token1: {
                    address: t1_address,
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: "79228162514264337593543950336".parse().unwrap()
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: None
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: None
                }
            ],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [
                { account: first_owner, amount: 2000.0 },
                { account: second_owner, amount: 1000.0 }
            ]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0,
                price_range: None
            },
            amm_pool: {
                token0: {
                    address: t0_address,
                    decimals: 18
                },
                token1: {
                    address: t1_address,
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: "79228162514264337593543950336".parse().unwrap()
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: None
                },
                {
                    owner: second_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: None
                }
            ],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [
                { account: first_owner, amount: 4000.0 },
                { account: second_owner, amount: 2000.0 }
            ]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0,
                price_range: None
            },
            amm_pool: {
                token0: {
                    address: t0_address,
                    decimals: 18
                },
                token1: {
                    address: t1_address,
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: "79228162514264337593543950336".parse().unwrap()
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: None
                },
                {
                    owner: first_owner,
                    weight: 500.0,
                    minimum_weight: 500.0,
                    lower_tick: -20,
                    upper_tick: -10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: None
                }
            ],
            tokenized_vault_positions: [],
            updates: [],
            distributions: [
                { account: first_owner, amount: 4000.0 }
            ]
        });

        test_concentrated_liquidity_scenario!({
            campaign: {
                from: 0,
                to: 20,
                interval_seconds: 5,
                multiplier: 1.0,
                price_range: None
            },
            amm_pool: {
                token0: {
                    address: t0_address,
                    decimals: 18
                },
                token1: {
                    address: t1_address,
                    decimals: 18
                },
                tick: 0,
                sqrt_price_x96: "79228162514264337593543950336".parse().unwrap()
            },
            positions: [
                {
                    owner: first_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: None
                },
                {
                    owner: second_owner,
                    weight: 1000.0,
                    minimum_weight: 1000.0,
                    lower_tick: -10,
                    upper_tick: 10,
                    liquidity: U256::ZERO,
                    tokenized_vault_id: Some(tokenized_vault_id.clone())
                }
            ],
            tokenized_vault_positions: [
                {
                    owner: third_owner,
                    weight: 200.0,
                    minimum_weight: 200.0,
                    liquidity: U256::from_str_radix("200000", 10).unwrap(),
                    tokenized_vault_id: tokenized_vault_id.clone(),
                },
                {
                    owner: fourth_owner,
                    weight: 800.0,
                    minimum_weight: 800.0,
                    liquidity: U256::from_str_radix("800000", 10).unwrap(),
                    tokenized_vault_id: tokenized_vault_id.clone(),
                }
            ],
            updates: [],
            distributions: [
                { account: first_owner, amount: 4000.0 },
                { account: third_owner, amount: 800.0 },
                { account: fourth_owner, amount: 3200.0 }
            ]
        });
    }
}
