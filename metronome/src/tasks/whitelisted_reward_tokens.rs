use std::{collections::HashMap, sync::Arc};

use alloy::{
    contract,
    primitives::U256,
    sol_types::{Error as SolError, SolCall},
};
use metrom_commons::contracts::{
    Metrom::{minimumRewardTokenRateCall, SetMinimumRewardTokenRateBundle},
    MetromClient,
    Multicall3::Call3,
    Multicall3Client,
};
use metrom_resolver_client::{ResolveError, ResolverClient};
use thiserror::Error;

use crate::{
    tx_manager::{SendTransactionsError, TransactionsManager},
    types::WhitelistedRewardToken,
};

#[derive(Error, Debug)]
pub enum UpdateError {
    #[error("Could not fetch current whitelisted reward token prices from DefiLlama")]
    FetchCurrentRates(#[source] contract::Error),
    #[error("Could not resolve current whitelisted reward token prices")]
    ResolvePrices(#[source] ResolveError),
    #[error("Could not get whitelisted reward token prices on out of resolved map")]
    GetResolvedPrices,
    #[error("Could not get current on-chain rate at index {0}")]
    GetCurrentRateAtIndex(usize),
    #[error("Could not decode fetch current rate call at index {0}")]
    DecodeCurrentRate(usize, #[source] SolError),
    #[error("Could not update on-chain state")]
    OnChain(#[source] SendTransactionsError),
}

#[derive(Clone)]
pub struct UpdateWhitelistedRewardTokenRatesParams {
    pub chain_id: i32,
    pub multicall_contract: Arc<Multicall3Client>,
    pub metrom_contract: Arc<MetromClient>,
    pub tx_manager: Arc<TransactionsManager>,
    pub whitelisted_reward_tokens: Arc<Vec<WhitelistedRewardToken>>,
    pub resolver: Arc<ResolverClient>,
}

#[tracing::instrument(skip_all)]
pub async fn update_whitelisted_reward_token_rates(
    params: Arc<UpdateWhitelistedRewardTokenRatesParams>,
) -> Result<(), UpdateError> {
    if params.whitelisted_reward_tokens.is_empty() {
        tracing::info!("No whitelisted reward tokens specified, returning");
        return Ok(());
    }

    let raw_current_rates = params
        .multicall_contract
        .aggregate3(
            params
                .whitelisted_reward_tokens
                .iter()
                .map(|token| Call3 {
                    target: *params.metrom_contract.address(),
                    callData: minimumRewardTokenRateCall::new((token.address,))
                        .abi_encode()
                        .into(),
                    allowFailure: false,
                })
                .collect(),
        )
        .call()
        .await
        .map_err(UpdateError::FetchCurrentRates)?
        .returnData;

    let mut current_rates = vec![];
    for (i, raw_current_rate) in raw_current_rates.into_iter().enumerate() {
        let current_rate =
            minimumRewardTokenRateCall::abi_decode_returns(&raw_current_rate.returnData, true)
                .map_err(|err| UpdateError::DecodeCurrentRate(i, err))?
                .minimumRate;

        current_rates.push(current_rate);
    }

    let updated_prices = params
        .resolver
        .resolve_prices(params.whitelisted_reward_tokens.iter().fold(
            HashMap::new(),
            |mut acc, token| {
                acc.entry(params.chain_id)
                    .or_default()
                    .insert(token.address);
                acc
            },
        ))
        .await
        .map_err(UpdateError::ResolvePrices)?
        .remove(&params.chain_id)
        .ok_or(UpdateError::GetResolvedPrices)?;

    // determine which prices have to be updated on-chain based on the new prices
    // and the set thresholds
    let mut current_rates_iter = current_rates.into_iter();
    let mut updates = vec![];
    for (i, token) in params.whitelisted_reward_tokens.iter().enumerate() {
        if let Some(updated_price) = updated_prices.get(&token.address) {
            let updated_rate = U256::from(f64::trunc(
                token.desired_usd_hourly_rate / updated_price * 10f64.powi(token.decimals as i32),
            ) as u64);

            let current_rate = current_rates_iter
                .next()
                .ok_or(UpdateError::GetCurrentRateAtIndex(i))?;

            if current_rate.is_zero() {
                tracing::info!(
                    "Updating rate for token {} as its current on-chain rate value is 0",
                    token.address
                );
                updates.push(SetMinimumRewardTokenRateBundle {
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
                    updates.push(SetMinimumRewardTokenRateBundle {
                        token: token.address,
                        minimumRate: updated_rate,
                    });
                } else {
                    tracing::info!(
                        "Not updating rate for reward token {} because of a {}% difference in price",
                        token.address,
                        difference * 100.0
                    )
                }
            }
        } else {
            tracing::warn!(
                "Could not fetch updated price from DefiLlama for token with id {}",
                token.defillama_id
            );
        }
    }

    if updates.is_empty() {
        tracing::info!("No reward token minimum rate updates available, skipping");
    } else {
        tracing::info!(
            "Updating {} reward token minimum rates on-chain",
            updates.len()
        );
        params
            .tx_manager
            .update_whitelisted_reward_token_rates(updates)
            .await
            .map_err(UpdateError::OnChain)?;
    }

    Ok(())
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
