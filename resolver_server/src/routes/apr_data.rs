use std::{collections::HashMap, sync::Arc};

use alloy::primitives::B256;
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{types::ByChainTypeAndId, unwrap_or_api_error};
use metrom_resolver_commons::{AprData, CampaignAprDataSelector};
use reqwest_middleware::reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<HashMap<B256, CampaignAprDataSelector>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, selector) in chains {
            let chain_call_context = unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            );
            futures.push(
                chain_call_context
                    .resolvers
                    .apr_data
                    .resolve_apr_data(
                        selector,
                        &chain_call_context.chain_adapter_client,
                        &chain_call_context.resolvers.tokens,
                        &call_context.coingecko_resolver,
                        &call_context.defillama_resolver,
                        &chain_call_context.resolvers.prices,
                        &chain_call_context.resolvers.amm,
                        &chain_call_context.resolvers.liquity_v2,
                        &chain_call_context.resolvers.gmx_v1,
                        &chain_call_context.resolvers.aave_v3,
                        &chain_call_context.resolvers.odyssey,
                        &chain_call_context.resolvers.erc4626_vaults,
                    )
                    .map_ok(move |apr_datas| (chain_type, chain_id, apr_datas)),
            );
        }
    }

    let mut apr_datas: ByChainTypeAndId<AprData> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_apr_datas) = result?;
        apr_datas
            .entry(chain_type)
            .or_default()
            .insert(chain_id, resolved_apr_datas);
    }

    Ok(warp::reply::json(&apr_datas))
}
