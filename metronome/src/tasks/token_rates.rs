use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::U256;
use anyhow::Context;
use metrom_chain_adapter_client::{ChainAdapterClient, SetMinimumTokenRateBundle};
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_resolver_client::{ByChainTypeAndId, ResolverClient};
use tracing::Instrument;

use crate::types::config::WhitelistedToken;

#[derive(Clone)]
pub struct UpdateTokenRatesParams {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub chain_adapter_client: Arc<ChainAdapterClient>,
    pub reward_tokens: Arc<Vec<WhitelistedToken>>,
    pub fee_tokens: Arc<Vec<WhitelistedToken>>,
    pub resolver: Arc<ResolverClient>,
}

pub async fn update_token_rates(params: Arc<UpdateTokenRatesParams>) -> anyhow::Result<()> {
    if params.reward_tokens.is_empty() && params.fee_tokens.is_empty() {
        tracing::info!("No reward nor fee tokens specified, returning");
        return Ok(());
    }

    let current_rates = params
        .chain_adapter_client
        .fetch_whitelisted_token_rates(
            params
                .reward_tokens
                .iter()
                .map(|token| token.address)
                .collect(),
            params
                .fee_tokens
                .iter()
                .map(|token| token.address)
                .collect(),
        )
        .await
        .with_context(|| {
            format!(
                "Could not fetch current rates from chain with id {}",
                params.chain_id
            )
        })?;

    let mut selector: ByChainTypeAndId<HashSet<Address>> = HashMap::new();
    for reward_token in params.reward_tokens.iter() {
        selector
            .entry(params.chain_type)
            .or_default()
            .entry(params.chain_id)
            .or_default()
            .insert(reward_token.address);
    }
    for fee_token in params.fee_tokens.iter() {
        selector
            .entry(params.chain_type)
            .or_default()
            .entry(params.chain_id)
            .or_default()
            .insert(fee_token.address);
    }
    let updated_prices = params
        .resolver
        .resolve_prices(selector)
        .in_current_span()
        .await?
        .remove(&params.chain_type)
        .with_context(|| {
            format!(
                "Could not get resolved token prices for chain with type {}",
                params.chain_type
            )
        })?
        .remove(&params.chain_id)
        .with_context(|| {
            format!(
                "Could not get resolved token prices for chain with type {} and id {}",
                params.chain_type, params.chain_id
            )
        })?;

    let reward_token_updates = process_updates(
        params.reward_tokens.clone(),
        &updated_prices,
        current_rates.reward_tokens,
    )?;
    let fee_token_updates = process_updates(
        params.fee_tokens.clone(),
        &updated_prices,
        current_rates.fee_tokens,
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
            .chain_adapter_client
            .update_whitelisted_token_rates(reward_token_updates, fee_token_updates)
            .in_current_span()
            .await
            .context("Could not update the token rates on-chain")?;
    }

    Ok(())
}

fn process_updates(
    tokens: Arc<Vec<WhitelistedToken>>,
    updated_prices: &HashMap<Address, f64>,
    mut current_rates: HashMap<Address, U256>,
) -> anyhow::Result<Vec<SetMinimumTokenRateBundle>> {
    let mut updates = vec![];

    for token in tokens.iter() {
        if let Some(updated_price) = updated_prices.get(&token.address) {
            let current_rate = current_rates.remove(&token.address).with_context(|| {
                format!(
                    "Could not find current rate for token with address {}",
                    token.address
                )
            })?;

            let updated_rate = U256::from(f64::trunc(
                token.desired_usd_hourly_rate / updated_price * 10f64.powi(token.decimals as i32),
            ) as u64);

            if current_rate.is_zero() {
                tracing::info!(
                    "Updating rate for token {} as its current on-chain rate value is 0",
                    token.address
                );
                updates.push(SetMinimumTokenRateBundle {
                    token_address: token.address,
                    minimum_rate: updated_rate,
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
                        token_address: token.address,
                        minimum_rate: updated_rate,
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
