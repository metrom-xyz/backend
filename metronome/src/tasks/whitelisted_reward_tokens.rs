use std::{
    collections::HashSet,
    sync::{Arc, LazyLock},
};

use alloy::{
    contract,
    primitives::{
        utils::{parse_units, UnitsError},
        U256,
    },
    sol_types::{Error as SolError, SolCall},
};
use metrom_commons::{
    clients::defillama::{DefiLlamaClient, FetchPricesError},
    types::BigDecimal,
};
use thiserror::Error;

use crate::{
    contract::{
        Metrom::{minimumRewardTokenRateCall, SetMinimumRewardTokenRateBundle},
        Multicall3::Call3,
    },
    tx_manager::{SendTransactionsError, TransactionsManager},
    types::{MetromContract, Multicall3Contract, WhitelistedRewardToken},
};

static BD_2: LazyLock<BigDecimal> = LazyLock::new(|| "2".parse::<BigDecimal>().unwrap());

#[derive(Error, Debug)]
pub enum UpdateError {
    #[error("Could not fetch current whitelisted reward token prices from DefiLlama")]
    FetchCurrentRates(#[source] contract::Error),
    #[error("Could not fetch current on-chain whitelisted reward token rates")]
    FetchPrices(#[source] FetchPricesError),
    #[error("Could not convert human readable rate to on-chain rate")]
    ParseUnits(#[source] UnitsError),
    #[error("Could not get current on-chain rate at index {0}")]
    GetCurrentRateAtIndex(usize),
    #[error("Could not decode fetch current rate call at index {0}")]
    DecodeCurrentRate(usize, #[source] SolError),
    #[error("Could not update on-chain state")]
    OnChain(#[source] SendTransactionsError),
}

#[derive(Clone)]
pub struct UpdateWhitelistedRewardTokenRatesParams {
    pub multicall_contract: Arc<Multicall3Contract>,
    pub metrom_contract: Arc<MetromContract>,
    pub tx_manager: Arc<TransactionsManager>,
    pub whitelisted_reward_tokens: Arc<Vec<WhitelistedRewardToken>>,
    pub defillama_client: Arc<DefiLlamaClient>,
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
                    callData: minimumRewardTokenRateCall::new((*token.address,))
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
        .defillama_client
        .fetch_prices(
            params
                .whitelisted_reward_tokens
                .iter()
                .map(|token| token.defillama_id.clone())
                .collect::<HashSet<String>>(),
        )
        .await
        .map_err(UpdateError::FetchPrices)?;

    // determine which prices have to be updated on-chain based on the new prices
    // and the set thresholds
    let mut current_rates_iter = current_rates.into_iter();
    let mut updates = vec![];
    for (i, token) in params.whitelisted_reward_tokens.iter().enumerate() {
        if let Some(updated_price) = updated_prices.get(&token.defillama_id) {
            let updated_rate: U256 = parse_units(
                &(token.desired_usd_hourly_rate.clone() / updated_price.clone()).to_string(),
                token.decimals as u8,
            )
            .map_err(UpdateError::ParseUnits)?
            .into();

            let current_rate = current_rates_iter
                .next()
                .ok_or(UpdateError::GetCurrentRateAtIndex(i))?;

            if current_rate.is_zero() {
                tracing::info!(
                    "Updating rate for token {} as its current on-chain rate value is 0",
                    token.address
                );
                updates.push(SetMinimumRewardTokenRateBundle {
                    token: *token.address,
                    minimumRate: updated_rate,
                });
            } else {
                let difference = absolute_percentage_difference(current_rate, updated_rate);
                if difference >= token.minimum_update_percentage_change {
                    tracing::info!(
                        "Updating rate for token {} as the %age difference is {}",
                        token.address,
                        difference.with_scale(2)
                    );
                    updates.push(SetMinimumRewardTokenRateBundle {
                        token: *token.address,
                        minimumRate: updated_rate,
                    });
                } else {
                    tracing::info!("Not updating whitelisted reward minimum token rate as the previous and current rate %age difference is {difference}")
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

fn absolute_percentage_difference(a: U256, b: U256) -> BigDecimal {
    let a: BigDecimal = a.into();
    let b: BigDecimal = b.into();
    let num = BigDecimal((a.clone() - b.clone()).abs());
    num / ((a + b) / BD_2.clone())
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
            )
            .with_scale(6),
            "0.012422".parse::<BigDecimal>().unwrap()
        );

        assert_eq!(
            absolute_percentage_difference(
                "1".parse::<U256>().unwrap(),
                "200".parse::<U256>().unwrap()
            )
            .with_scale(4),
            "1.9800".parse::<BigDecimal>().unwrap()
        );
    }
}
