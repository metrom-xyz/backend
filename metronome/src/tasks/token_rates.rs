use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    vec::IntoIter,
};

use alloy::{
    primitives::{Address, U256},
    sol_types::SolCall,
};
use anyhow::Context;
use metrom_commons::contracts::{
    Metrom::{minimumFeeTokenRateCall, minimumRewardTokenRateCall, SetMinimumTokenRateBundle},
    MetromClient,
    Multicall3::Call3,
    Multicall3Client,
};
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{tx_manager::TransactionsManager, types::config::WhitelistedToken};

#[derive(Clone)]
pub struct UpdateTokenRatesParams {
    pub chain_id: i32,
    pub multicall_contract: Arc<Multicall3Client>,
    pub metrom_contract: Arc<MetromClient>,
    pub tx_manager: Arc<TransactionsManager>,
    pub reward_tokens: Arc<Vec<WhitelistedToken>>,
    pub fee_tokens: Arc<Vec<WhitelistedToken>>,
    pub resolver: Arc<ResolverClient>,
}

pub async fn update_token_rates(params: Arc<UpdateTokenRatesParams>) -> anyhow::Result<()> {
    if params.reward_tokens.is_empty() && params.fee_tokens.is_empty() {
        tracing::info!("No reward nor fee tokens specified, returning");
        return Ok(());
    }

    let mut current_rate_calls = vec![];

    for reward_token in params.reward_tokens.iter() {
        current_rate_calls.push(Call3 {
            target: *params.metrom_contract.address(),
            callData: minimumRewardTokenRateCall::new((reward_token.address,))
                .abi_encode()
                .into(),
            allowFailure: false,
        });
    }

    for fee_token in params.fee_tokens.iter() {
        current_rate_calls.push(Call3 {
            target: *params.metrom_contract.address(),
            callData: minimumFeeTokenRateCall::new((fee_token.address,))
                .abi_encode()
                .into(),
            allowFailure: false,
        });
    }

    let raw_current_rates = params
        .multicall_contract
        .aggregate3(current_rate_calls)
        .call()
        .await
        .context("Could not fetch current rates using multicall")?
        .returnData;

    let mut current_rates = vec![];
    for raw_current_rate in raw_current_rates.into_iter() {
        // even though the called function for reward and fee token rates has a different
        // overall signature the return value is of the same shape, so we can just use one
        // of the 2 to decode everything here
        let current_rate =
            minimumRewardTokenRateCall::abi_decode_returns(&raw_current_rate.returnData, true)
                .context("Could not ABI-decode rates response")?
                .minimumRate;

        current_rates.push(current_rate);
    }

    let mut resolve_prices_params: HashMap<i32, HashSet<Address>> = HashMap::new();

    for reward_token in params.reward_tokens.iter() {
        resolve_prices_params
            .entry(params.chain_id)
            .or_default()
            .insert(reward_token.address);
    }

    for fee_token in params.fee_tokens.iter() {
        resolve_prices_params
            .entry(params.chain_id)
            .or_default()
            .insert(fee_token.address);
    }

    let mut updated_prices = params
        .resolver
        .resolve_prices(resolve_prices_params)
        .in_current_span()
        .await?
        .remove(&params.chain_id)
        .context("Could not get resolved token prices")?;

    let mut current_rates_iter = current_rates.into_iter();

    let reward_token_updates = process_updates(
        params.reward_tokens.clone(),
        &mut updated_prices,
        &mut current_rates_iter,
    )?;
    let fee_token_updates = process_updates(
        params.fee_tokens.clone(),
        &mut updated_prices,
        &mut current_rates_iter,
    )?;

    if reward_token_updates.is_empty() && fee_token_updates.is_empty() {
        tracing::info!("No reward or fee token rate updates available, skipping");
    } else {
        tracing::info!(
            "Updating {} reward token and {} fee token rates on-chain",
            reward_token_updates.len(),
            fee_token_updates.len()
        );
        params
            .tx_manager
            .update_token_rates(reward_token_updates, fee_token_updates)
            .in_current_span()
            .await
            .context("Could not update the token rates on-chain")?;
    }

    Ok(())
}

fn process_updates(
    tokens: Arc<Vec<WhitelistedToken>>,
    updated_prices: &mut HashMap<Address, f64>,
    current_rates_iter: &mut IntoIter<U256>,
) -> anyhow::Result<Vec<SetMinimumTokenRateBundle>> {
    let mut updates = vec![];

    for token in tokens.iter() {
        if let Some(updated_price) = updated_prices.get(&token.address) {
            let current_rate = current_rates_iter
                .next()
                .context("Could not progress rates iterator further")?;

            let updated_rate = U256::from(f64::trunc(
                token.desired_usd_hourly_rate / updated_price * 10f64.powi(token.decimals as i32),
            ) as u64);

            if current_rate.is_zero() {
                tracing::info!(
                    "Updating rate for token {} as its current on-chain rate value is 0",
                    token.address
                );
                updates.push(SetMinimumTokenRateBundle {
                    token: token.address,
                    minimumRate: updated_rate,
                });
            } else {
                let difference = absolute_percentage_difference(current_rate, updated_rate);
                if difference >= token.minimum_update_percentage_change {
                    tracing::info!(
                        "Updating rate for token {} as the %age difference is {}",
                        token.address,
                        difference
                    );
                    updates.push(SetMinimumTokenRateBundle {
                        token: token.address,
                        minimumRate: updated_rate,
                    });
                } else {
                    tracing::info!(
                            "Not updating rate for reward token {} because of a {}% difference in price",
                            token.address,
                            difference * 100.0
                        );
                }
            }
        } else {
            tracing::warn!("Could not resolve price for token {}", token.address);
        }
    }

    Ok(updates)
}

fn absolute_percentage_difference(a: U256, b: U256) -> f64 {
    let a: f64 = a.into();
    let b: f64 = b.into();

    if a == 0.0 && b == 0.0 {
        0.0
    } else {
        (a - b).abs() / ((a + b) / 2.0)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_absolute_percentage_difference() {
        assert_eq!(
            absolute_percentage_difference(
                "80".parse::<U256>().unwrap(),
                "81".parse::<U256>().unwrap()
            ),
            0.012422360248447204
        );

        assert_eq!(
            absolute_percentage_difference(
                "1".parse::<U256>().unwrap(),
                "200".parse::<U256>().unwrap()
            ),
            1.9800995024875623
        );
    }
}
