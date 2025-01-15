use std::sync::Arc;

use alloy::primitives::map::HashMap;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::{
    routes::v1::error::ApiError,
    types::{AmmPoolWithTvlAndAddress, CallContext, Token, UtoipaAddress},
};

use super::error::GetPoolsError;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    resolved_tokens: HashMap<UtoipaAddress, Token>,
    amm_pools: Vec<AmmPoolWithTvlAndAddress>,
}

/// Gets valid campaign target pools.
///
/// Given a chain id and an AMM, gets all the valid pools on which a Metrom
/// campaign can be created on in that chain and on that AMM.
#[utoipa::path(
    get,
    path = "/pools/{chainId}/{dex}",
    tag = "Pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("dex" = String, Path, description = "The id of the targeted dex.")
    ),
    responses(
        (
            status = 200,
            description = "A full list of AMM pools on which a Metrom campaign can be created in the targeted chain for the targeted AMM.",
            body = Response
        )
    )
)]
pub async fn get_pools(
    call_context: Arc<CallContext>,
    chain_id: i32,
    dex: String,
) -> Result<impl Reply, Rejection> {
    let minimum_usd_tvl = call_context
        .chain_context
        .get(&chain_id)
        .ok_or(warp::reject::custom(ApiError::GetPools(
            chain_id,
            dex.clone(),
            GetPoolsError::UnsupportedChain,
        )))?
        .pools_minimum_usd_tvl;

    let pools = call_context
        .resolver
        .get_amm_pools_with_usd_tvl(chain_id, dex.clone())
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetPools(
                chain_id,
                dex,
                GetPoolsError::Resolve(err),
            ))
        })?;

    let mut resolved_tokens: HashMap<UtoipaAddress, Token> = HashMap::new();
    let mut amm_pools = Vec::with_capacity(pools.len());
    for (address, pool) in pools.into_iter() {
        if pool.usd_tvl < minimum_usd_tvl {
            continue;
        }

        amm_pools.push(AmmPoolWithTvlAndAddress {
            address: address.into(),
            dex: pool.dex,
            amm: pool.amm,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| {
                    resolved_tokens.insert(
                        token.address.into(),
                        Token {
                            decimals: token.decimals,
                            symbol: token.symbol.clone(),
                            name: token.name,
                        },
                    );
                    token.address.into()
                })
                .collect(),
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
        });
    }

    amm_pools.sort_by(
        |a: &AmmPoolWithTvlAndAddress, b: &AmmPoolWithTvlAndAddress| {
            b.usd_tvl.partial_cmp(&a.usd_tvl).unwrap()
        },
    );

    Ok(warp::reply::json(&Response {
        resolved_tokens,
        amm_pools,
    }))
}
