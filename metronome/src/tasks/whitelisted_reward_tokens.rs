use std::{
    collections::HashSet,
    sync::{Arc, OnceLock},
};

use ethers::{
    contract::MulticallError,
    providers::{JsonRpcClient, Provider},
    types::U256,
    utils::{parse_units, ConversionError},
};
use metrom_commons::{
    clients::defillama::{DefiLlamaClient, FetchPricesError},
    types::BigDecimal,
};
use thiserror::Error;
use tokio::sync::Mutex;

use crate::{
    contract::metrom::SetMinimumRewardTokenRateBundle,
    tx_manager::{SendTransactionsError, TxManager},
    types::{MetromContract, MulticallContract, WhitelistedRewardToken},
};

fn bd_2() -> BigDecimal {
    static VALUE: OnceLock<BigDecimal> = OnceLock::new();
    VALUE
        .get_or_init(|| "2".parse::<BigDecimal>().unwrap())
        .clone()
}

#[derive(Error, Debug)]
pub enum UpdateError<C: JsonRpcClient + 'static> {
    #[error("Could not fetch current whitelisted reward token prices from DefiLlama")]
    FetchCurrentRates(#[source] MulticallError<Provider<C>>),
    #[error("Could not fetch current on-chain whitelisted reward token rates")]
    FetchPrices(#[source] FetchPricesError),
    #[error("Could not convert human readable rate to on-chain rate")]
    ParseUnits(#[source] ConversionError),
    #[error("Could not get current on-chain rate at index {0}")]
    GetCurrentRateAtIndex(usize),
    #[error("Could not update on-chain state")]
    OnChain(#[source] SendTransactionsError<C>),
}

#[derive(Clone)]
pub struct UpdateWhitelistedRewardTokenRatesParams<C: JsonRpcClient + 'static> {
    pub multicall_contract: Arc<Mutex<MulticallContract<C>>>,
    pub metrom_contract: Arc<MetromContract<C>>,
    pub tx_manager: Arc<TxManager<C>>,
    pub whitelisted_reward_tokens: Arc<Vec<WhitelistedRewardToken>>,
    pub defillama_client: Arc<DefiLlamaClient>,
}

#[tracing::instrument(skip_all)]
pub async fn update_whitelisted_reward_token_rates<C: JsonRpcClient + 'static>(
    params: Arc<UpdateWhitelistedRewardTokenRatesParams<C>>,
) -> Result<(), UpdateError<C>> {
    let mut locked_multicall = params.multicall_contract.lock().await;
    let mut current_rates_iter = locked_multicall
        .add_calls(
            false,
            params.whitelisted_reward_tokens.iter().map(|token| {
                params
                    .metrom_contract
                    .minimum_reward_token_rate(*token.address)
            }),
        )
        .call_array::<U256>()
        .await
        .map_err(UpdateError::FetchCurrentRates)?
        .into_iter();
    locked_multicall.clear_calls();
    // manually release the mutex
    drop(locked_multicall);

    let mut updated_prices = params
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
    let mut updates = vec![];
    for (i, token) in params.whitelisted_reward_tokens.iter().enumerate() {
        if let Some(updated_price) = updated_prices.remove(&token.defillama_id) {
            let updated_rate: U256 = parse_units(
                (token.desired_usd_hourly_rate.clone() / updated_price).to_string(),
                token.decimals,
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
                    minimum_rate: updated_rate,
                });
            } else {
                let difference =
                    absolute_percentage_difference(current_rate, updated_rate).with_scale(4);
                if difference >= token.minimum_update_percentage_change {
                    tracing::info!(
                        "Updating rate for token {} as the %age difference is {}",
                        token.address,
                        difference
                    );
                    updates.push(SetMinimumRewardTokenRateBundle {
                        token: *token.address,
                        minimum_rate: updated_rate,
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
    num / ((a + b) / bd_2())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_absolute_percentage_difference() {
        assert_eq!(
            absolute_percentage_difference(
                U256::from_dec_str("80").unwrap(),
                U256::from_dec_str("81").unwrap()
            )
            .with_scale(6),
            "0.012422".parse::<BigDecimal>().unwrap()
        );

        assert_eq!(
            absolute_percentage_difference(
                U256::from_dec_str("1").unwrap(),
                U256::from_dec_str("200").unwrap()
            )
            .with_scale(4),
            "1.9800".parse::<BigDecimal>().unwrap()
        );
    }
}
