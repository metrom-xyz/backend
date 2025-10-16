use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::transports::http::reqwest::StatusCode;
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address},
    unwrap_or_api_error,
};
use metrom_data_sources::humanize_u256;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Reply, reject::Rejection};

use crate::types::CallContext;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DistributedToken {
    /// The symobl of the distributed token
    pub symbol: String,
    /// The name of the distributed token
    pub name: String,
    /// The name of the distributed token
    pub decimals: i32,
    /// The total USD value distributed for the token
    pub usd_distributed: f64,
    /// The total USD value saved for the token
    pub usd_recovered: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    /// A distributed value breakdown
    #[schema(value_type = HashMap<String, HashMap<String, HashMap<String, DistributedToken>>>)]
    pub breakdown: ByChainTypeAndId<HashMap<Address, DistributedToken>>,
    /// The total USD value distributed
    pub usd_distributed: f64,
    /// The total USD value recovered
    pub usd_recovered: f64,
}

/// Gets base metrics.
///
/// Returns a breakdown of base metrics over all the lifespan of the Metrom project.
#[utoipa::path(
    get,
    operation_id = "get-base-metrics-v1",
    path = "/base",
    tag = "Base",
    responses(
        (
            status = 200,
            description = "A bundle containing basic protocol metrics such as total distributed rewards and saved value.",
            body = Response
        )
    ),
)]
pub async fn get_base(call_context: Arc<CallContext>) -> Result<impl Reply, Rejection> {
    let distributed = unwrap_or_api_error!(
        call_context
            .db
            .get_token_distributions_across_chains()
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not get distributions aross chains from the database"
    );

    let mut selector: ByChainTypeAndId<HashSet<Address>> = HashMap::new();
    for (chain_type, chain_ids) in distributed.iter() {
        let supported_chain_ids =
            if let Some(supported_chain_ids) = call_context.supported_chains.get(chain_type) {
                supported_chain_ids
            } else {
                continue;
            };

        let by_chain_type = selector.entry(*chain_type).or_default();
        for (chain_id, tokens) in chain_ids.iter() {
            if !supported_chain_ids.contains(chain_id) {
                continue;
            }

            let by_chain_id = by_chain_type.entry(*chain_id).or_default();
            for token_address in tokens.keys() {
                by_chain_id.insert(*token_address);
            }
        }
    }

    let mut priced_tokens = unwrap_or_api_error!(
        call_context.resolver.resolve_priced_tokens(selector).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not fetch resolved priced tokens"
    );

    let mut response = Response {
        breakdown: HashMap::new(),
        usd_distributed: 0.0,
        usd_recovered: 0.0,
    };

    for (chain_type, chain_ids) in distributed.into_iter() {
        let supported_chain_ids =
            if let Some(supported_chain_ids) = call_context.supported_chains.get(&chain_type) {
                supported_chain_ids
            } else {
                continue;
            };

        let by_chain_type = priced_tokens.entry(chain_type).or_default();
        let breakdown_by_chain_type = response.breakdown.entry(chain_type).or_default();
        for (chain_id, tokens) in chain_ids.into_iter() {
            if !supported_chain_ids.contains(&chain_id) {
                continue;
            }

            let by_chain_id = by_chain_type.entry(chain_id).or_default();
            let breakdown_by_chain_id = breakdown_by_chain_type.entry(chain_id).or_default();
            for (token_address, amounts) in tokens.into_iter() {
                if let Some(priced_token) = by_chain_id.remove(&token_address) {
                    let humanized_distributed_amount = unwrap_or_api_error!(
                        humanize_u256(amounts.distributed, priced_token.decimals as u8),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Could not humanize distributed amount for token {} in chain with type {} and id {}",
                        token_address,
                        chain_type,
                        chain_id
                    );
                    let usd_distributed = humanized_distributed_amount * priced_token.usd_price;

                    let humanized_recovered_amount = unwrap_or_api_error!(
                        humanize_u256(amounts.recovered, priced_token.decimals as u8),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Could not humanize recovered amount for token {} in chain with type {} and id {}",
                        token_address,
                        chain_type,
                        chain_id
                    );
                    let usd_recovered = humanized_recovered_amount * priced_token.usd_price;

                    breakdown_by_chain_id.insert(
                        token_address,
                        DistributedToken {
                            name: priced_token.name,
                            symbol: priced_token.symbol,
                            decimals: priced_token.decimals,
                            usd_distributed,
                            usd_recovered,
                        },
                    );
                    response.usd_distributed += usd_distributed;
                    response.usd_recovered += usd_recovered;
                } else {
                    tracing::warn!(
                        "Could not fetch priced token with address {} in chain with type {} and id {}, data will be incomplete",
                        token_address,
                        chain_type,
                        chain_id
                    );
                }
            }
        }
    }

    Ok(warp::reply::json(&response))
}
