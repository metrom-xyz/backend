use std::{collections::HashMap, sync::Arc};

use anyhow::Context;
use futures::{StreamExt, stream::FuturesUnordered};
use metrom_chain_adapter_client::Token;
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_resolver_commons::{PricedToken, PricedTokenWithTotalSupply, ResolveTokensQuery};
use reqwest::StatusCode;
use serde::Serialize;
use warp::{Rejection, Reply};

use crate::types::CallContext;

#[derive(Serialize)]
#[serde(untagged)]
enum ResolvedTokens {
    Simple(HashMap<Address, Token>),
    Priced(HashMap<Address, PricedToken>),
    PricedWithTvl(HashMap<Address, PricedTokenWithTotalSupply>),
}

pub async fn resolve(
    call_context: Arc<CallContext>,
    query: ResolveTokensQuery,
    body: ByChainTypeAndId<Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let coingecko_resolver = &call_context.coingecko_resolver;
    let defillama_resolver = &call_context.defillama_resolver;

    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body.into_iter() {
        for (chain_id, addresses) in chains.into_iter() {
            let call_context = unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            );

            futures.push(async move {
                let tokens = call_context
                    .chain_adapter_client
                    .fetch_tokens_metadata(addresses.into_iter().collect())
                    .await
                    .context("Could not resolve tokens metadata")?;

                Ok::<(ChainType, i32, ResolvedTokens), anyhow::Error>((
                    chain_type,
                    chain_id,
                    if query
                        .with_usd_prices
                        .is_some_and(|with_usd_prices| with_usd_prices)
                    {
                        ResolvedTokens::Priced(
                            call_context
                                .resolvers
                                .tokens
                                .resolve_priced(
                                    tokens,
                                    coingecko_resolver,
                                    defillama_resolver,
                                    &call_context.resolvers.prices,
                                )
                                .await
                                .context("Could not resolve priced tokens")?,
                        )
                    } else if query
                        .with_usd_total_supply
                        .is_some_and(|with_usd_tvls| with_usd_tvls)
                    {
                        ResolvedTokens::PricedWithTvl(
                            call_context
                                .resolvers
                                .tokens
                                .resolve_priced_with_usd_total_supply(
                                    tokens,
                                    coingecko_resolver,
                                    defillama_resolver,
                                    &call_context.resolvers.prices,
                                )
                                .await
                                .context("Could not resolve priced tokens with USD total supply")?,
                        )
                    } else {
                        ResolvedTokens::Simple(tokens)
                    },
                ))
            });
        }
    }

    let mut out: ByChainTypeAndId<ResolvedTokens> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_tokens) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve tokens"
        );
        out.entry(chain_type)
            .or_default()
            .entry(chain_id)
            .insert_entry(resolved_tokens);
    }

    Ok(warp::reply::json(&out))
}
