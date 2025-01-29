use std::collections::HashMap;

use alloy::primitives::Address;

use crate::subgraph::amms::PriceableAmmPool;

pub fn resolve_priceable_pool_token_prices(
    priceable_pools: &[PriceableAmmPool],
    minimum_base_token_usd_liquidity: Option<f64>,
    base_token_usd_prices: &HashMap<Address, f64>,
) -> HashMap<Address, f64> {
    #[derive(Debug)]
    struct PriceWithWeight {
        usd_price: f64,
        weight: f64,
    }

    let mut resolved: HashMap<Address, PriceWithWeight> = HashMap::new();

    for priceable_pool in priceable_pools.iter() {
        match priceable_pool {
            PriceableAmmPool::Concentrated(priceable_pool) => {
                let token0_usd_price = base_token_usd_prices
                    .get(&priceable_pool.token0.address)
                    .copied();
                let token1_usd_price = base_token_usd_prices
                    .get(&priceable_pool.token1.address)
                    .copied();

                let (weighted_token0_usd_price, weighted_token1_usd_price) =
                    match (token0_usd_price, token1_usd_price) {
                        (Some(token0_usd_price), Some(token1_usd_price)) => (
                            PriceWithWeight {
                                usd_price: token0_usd_price,
                                weight: f64::MAX,
                            },
                            PriceWithWeight {
                                usd_price: token1_usd_price,
                                weight: f64::MAX,
                            },
                        ),
                        (Some(token0_usd_price), None) => (
                            PriceWithWeight {
                                usd_price: token0_usd_price,
                                weight: f64::MAX,
                            },
                            PriceWithWeight {
                                usd_price: token0_usd_price * (1.0 / priceable_pool.price),
                                weight: token0_usd_price * priceable_pool.token0.tvl,
                            },
                        ),
                        (None, Some(token1_usd_price)) => (
                            PriceWithWeight {
                                usd_price: token1_usd_price * priceable_pool.price,
                                weight: token1_usd_price * priceable_pool.token1.tvl,
                            },
                            PriceWithWeight {
                                usd_price: token1_usd_price,
                                weight: f64::MAX,
                            },
                        ),
                        (None, None) => {
                            // no priced tokens in the pool, let's skip it...
                            continue;
                        }
                    };

                if minimum_base_token_usd_liquidity.map_or(
                    true,
                    |minimum_base_token_usd_liquidity| {
                        weighted_token0_usd_price.weight >= minimum_base_token_usd_liquidity
                    },
                ) && resolved.get(&priceable_pool.token0.address).map_or(
                    true,
                    |previous_weighted_price| {
                        weighted_token0_usd_price.weight > previous_weighted_price.weight
                    },
                ) {
                    resolved.insert(priceable_pool.token0.address, weighted_token0_usd_price);
                }

                if minimum_base_token_usd_liquidity.map_or(
                    true,
                    |minimum_base_token_usd_liquidity| {
                        weighted_token1_usd_price.weight >= minimum_base_token_usd_liquidity
                    },
                ) && resolved.get(&priceable_pool.token1.address).map_or(
                    true,
                    |previous_weighted_price| {
                        weighted_token1_usd_price.weight > previous_weighted_price.weight
                    },
                ) {
                    resolved.insert(priceable_pool.token1.address, weighted_token1_usd_price);
                }
            }
            PriceableAmmPool::StableSwap(priceable_pool) => {
                let mut base_token_usd_tvl = 0.0;
                let mut total_measurements = 0usize;

                let mut unpriced_tokens = vec![];

                if let Some(usd_price) = base_token_usd_prices.get(&priceable_pool.token0.address) {
                    resolved.insert(
                        priceable_pool.token0.address,
                        PriceWithWeight {
                            usd_price: *usd_price,
                            weight: f64::MAX,
                        },
                    );
                    base_token_usd_tvl += usd_price * priceable_pool.token0.tvl;
                    total_measurements += 1;
                } else {
                    unpriced_tokens.push(&priceable_pool.token0);
                }

                if let Some(usd_price) = base_token_usd_prices.get(&priceable_pool.token1.address) {
                    resolved.insert(
                        priceable_pool.token1.address,
                        PriceWithWeight {
                            usd_price: *usd_price,
                            weight: f64::MAX,
                        },
                    );
                    base_token_usd_tvl += usd_price * priceable_pool.token1.tvl;
                    total_measurements += 1;
                } else {
                    unpriced_tokens.push(&priceable_pool.token1);
                }

                if let Some(token2) = &priceable_pool.token2 {
                    if let Some(usd_price) = base_token_usd_prices.get(&token2.address) {
                        resolved.insert(
                            token2.address,
                            PriceWithWeight {
                                usd_price: *usd_price,
                                weight: f64::MAX,
                            },
                        );
                        base_token_usd_tvl += usd_price * token2.tvl;
                        total_measurements += 1;
                    } else {
                        unpriced_tokens.push(token2);
                    }
                }

                if let Some(minimum_base_token_usd_liquidity) = minimum_base_token_usd_liquidity {
                    if base_token_usd_tvl < minimum_base_token_usd_liquidity {
                        continue;
                    }
                }

                let average_base_token_usd_tvl = base_token_usd_tvl / total_measurements as f64;

                for token in unpriced_tokens.iter() {
                    if resolved
                        .get(&token.address)
                        .map_or(true, |previous_weighted_price| {
                            average_base_token_usd_tvl > previous_weighted_price.weight
                        })
                    {
                        resolved.insert(
                            token.address,
                            PriceWithWeight {
                                usd_price: average_base_token_usd_tvl / token.tvl,
                                weight: average_base_token_usd_tvl,
                            },
                        );
                    }
                }
            }
        }
    }

    resolved
        .into_iter()
        .map(|(address, weighted_price)| (address, weighted_price.usd_price))
        .collect()
}

pub fn resolve_priceable_pools_tvl(
    priceable_pools: Vec<PriceableAmmPool>,
    minimum_base_token_usd_liquidity: Option<f64>,
    base_token_usd_prices: &HashMap<Address, f64>,
) -> HashMap<Address, f64> {
    let mut resolved = HashMap::new();

    let resolved_prices = resolve_priceable_pool_token_prices(
        &priceable_pools,
        minimum_base_token_usd_liquidity,
        base_token_usd_prices,
    );

    'outer: for priceable_pool in priceable_pools.into_iter() {
        let (address, usd_tvl) = match priceable_pool {
            PriceableAmmPool::Concentrated(priceable_pool) => {
                let token0_usd_price = resolved_prices.get(&priceable_pool.token0.address);
                let token1_usd_price = resolved_prices.get(&priceable_pool.token1.address);

                let usd_tvl = match (token0_usd_price, token1_usd_price) {
                    (Some(token0_usd_price), Some(token1_usd_price)) => {
                        (priceable_pool.token0.tvl) * token0_usd_price
                            + (priceable_pool.token1.tvl * token1_usd_price)
                    }
                    _ => {
                        continue 'outer;
                    }
                };

                (priceable_pool.address, usd_tvl)
            }
            PriceableAmmPool::StableSwap(priceable_pool) => {
                let token0_usd_price = resolved_prices.get(&priceable_pool.token0.address);
                let token1_usd_price = resolved_prices.get(&priceable_pool.token1.address);

                let usd_tvl = match (token0_usd_price, token1_usd_price) {
                    (Some(token0_usd_price), Some(token1_usd_price)) => {
                        let mut usd_tvl = (priceable_pool.token0.tvl) * token0_usd_price
                            + (priceable_pool.token1.tvl * token1_usd_price);

                        if let Some(token2) = priceable_pool.token2 {
                            if let Some(usd_price) = resolved_prices.get(&token2.address) {
                                usd_tvl += token2.tvl * usd_price;
                            } else {
                                continue 'outer;
                            }
                        }

                        usd_tvl
                    }
                    _ => {
                        continue 'outer;
                    }
                };

                (priceable_pool.address, usd_tvl)
            }
        };

        resolved.insert(address, usd_tvl);
    }

    resolved
}
