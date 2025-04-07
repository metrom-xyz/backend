use std::collections::HashMap;

use alloy::primitives::Address;
use metrom_commons::{
    subgraphs::amms::{PriceableAmmPool, PriceableToken, TokenWithTvl},
    types::amm_pool_id::AmmPoolId,
};

pub fn resolve_priceable_pool_token_prices(
    priceable_pools: &HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>,
    minimum_base_token_usd_liquidity: Option<f64>,
    base_token_usd_prices: &HashMap<Address, f64>,
) -> HashMap<Address, f64> {
    #[derive(Debug)]
    struct PriceWithWeight {
        usd_price: f64,
        weight: f64,
    }

    let mut resolved: HashMap<Address, PriceWithWeight> = HashMap::new();

    for priceable_pool in priceable_pools.values() {
        struct Reference<'a> {
            token: &'a PriceableToken,
            weight: f64,
            usd_price: f64,
        }

        let (reference_base_token, total_base_token_usd_tvl) =
            priceable_pool
                .tokens
                .iter()
                .fold((None::<Reference>, 0.0), |mut acc, token| {
                    if let Some(usd_price) = base_token_usd_prices.get(&token.address) {
                        resolved.insert(
                            token.address,
                            PriceWithWeight {
                                usd_price: *usd_price,
                                weight: f64::MAX,
                            },
                        );

                        let usd_tvl = token.tvl * *usd_price;
                        if acc.0.as_ref().is_none_or(|token| token.weight < usd_tvl) {
                            acc.0 = Some(Reference {
                                token,
                                weight: usd_tvl,
                                usd_price: *usd_price,
                            });
                        }

                        acc.1 += usd_tvl;
                    }
                    acc
                });

        if let Some(ref reference_base_token) = reference_base_token {
            for token in priceable_pool.tokens.iter() {
                let usd_price = token.token0_price / reference_base_token.token.token0_price
                    * reference_base_token.usd_price;

                if minimum_base_token_usd_liquidity.is_none_or(|minimum_base_token_usd_liquidity| {
                    total_base_token_usd_tvl >= minimum_base_token_usd_liquidity
                }) && resolved
                    .get(&token.address)
                    .is_none_or(|previous_weighted_price| {
                        total_base_token_usd_tvl > previous_weighted_price.weight
                    })
                {
                    resolved.insert(
                        token.address,
                        PriceWithWeight {
                            usd_price,
                            weight: total_base_token_usd_tvl,
                        },
                    );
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
    priceable_pools: &HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>,
    base_token_pools: &HashMap<AmmPoolId, PriceableAmmPool<TokenWithTvl>>,
    minimum_base_token_usd_liquidity: Option<f64>,
    base_token_usd_prices: &HashMap<Address, f64>,
) -> HashMap<AmmPoolId, f64> {
    let mut resolved = HashMap::new();

    'outer: for (pool_id, pool) in base_token_pools.iter() {
        let mut usd_tvl = 0.0;
        for token in pool.tokens.iter() {
            if let Some(usd_price) = base_token_usd_prices.get(&token.address) {
                usd_tvl += token.tvl * usd_price;
            } else {
                continue 'outer;
            }
        }
        resolved.insert(*pool_id, usd_tvl);
    }

    let resolved_prices = resolve_priceable_pool_token_prices(
        priceable_pools,
        minimum_base_token_usd_liquidity,
        base_token_usd_prices,
    );

    'outer: for (pool_id, priceable_pool) in priceable_pools.iter() {
        let mut usd_tvl = 0.0;

        for token in priceable_pool.tokens.iter() {
            if let Some(usd_price) = resolved_prices.get(&token.address) {
                usd_tvl += token.tvl * usd_price;
            } else {
                continue 'outer;
            }
        }

        resolved.insert(*pool_id, usd_tvl);
    }

    resolved
}
