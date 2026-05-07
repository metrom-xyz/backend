use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{
    Json,
    extract::{Query, State},
    response::IntoResponse,
};
use futures::{StreamExt, stream::FuturesUnordered};
use metrom_chain_adapter_client::Token;
use metrom_commons::{
    http::ApiError,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
};
use metrom_resolver_commons::{PricedToken, PricedTokenWithTotalSupply, ResolveTokensQuery};
use reqwest_middleware::reqwest::StatusCode;
use serde::Serialize;

use crate::types::CallContext;

#[derive(Serialize)]
#[serde(untagged)]
enum ResolvedTokens {
    Simple(HashMap<Address, Token>),
    Priced(HashMap<Address, PricedToken>),
    PricedWithTvl(HashMap<Address, PricedTokenWithTotalSupply>),
}

pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Query(query): Query<ResolveTokensQuery>,
    Json(body): Json<ByChainTypeAndId<Vec<Address>>>,
) -> Result<impl IntoResponse, ApiError> {
    let coingecko_resolver = &call_context.coingecko_resolver;
    let defillama_resolver = &call_context.defillama_resolver;

    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, addresses) in chains {
            let chain_call_context = call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?;
            let addresses: HashSet<Address> = addresses.into_iter().collect();

            futures.push(async move {
                Ok::<(ChainType, i32, ResolvedTokens), ApiError>((
                    chain_type,
                    chain_id,
                    if query
                        .with_usd_prices
                        .is_some_and(|with_usd_prices| with_usd_prices)
                    {
                        ResolvedTokens::Priced(
                            chain_call_context
                                .resolvers
                                .tokens
                                .resolve_priced(
                                    addresses,
                                    &chain_call_context.chain_adapter_client,
                                    coingecko_resolver,
                                    defillama_resolver,
                                    &chain_call_context.resolvers.prices,
                                )
                                .await?,
                        )
                    } else if query
                        .with_usd_total_supply
                        .is_some_and(|with_usd_tvls| with_usd_tvls)
                    {
                        ResolvedTokens::PricedWithTvl(
                            chain_call_context
                                .resolvers
                                .tokens
                                .resolve_priced_with_usd_total_supply(
                                    addresses,
                                    &chain_call_context.chain_adapter_client,
                                    coingecko_resolver,
                                    defillama_resolver,
                                    &chain_call_context.resolvers.prices,
                                )
                                .await?,
                        )
                    } else {
                        ResolvedTokens::Simple(
                            chain_call_context
                                .resolvers
                                .tokens
                                .resolve_unpriced(
                                    addresses,
                                    &chain_call_context.chain_adapter_client,
                                )
                                .await?,
                        )
                    },
                ))
            });
        }
    }

    let mut out: ByChainTypeAndId<ResolvedTokens> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, tokens) = result?;
        out.entry(chain_type)
            .or_default()
            .entry(chain_id)
            .insert_entry(tokens);
    }

    Ok(Json(out))
}
