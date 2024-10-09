use futures::{stream::FuturesUnordered, StreamExt, TryFutureExt};
use metrom_commons::types::{Address, BigUint, Bytes32};
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::{
    error::{ApiError, GetReimboursementsError},
    types::CallContext,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetReimboursementsQuery {
    pub user: Address,
}

pub async fn get_reimboursements(
    call_context: CallContext,
    query: GetReimboursementsQuery,
) -> Result<impl Reply, Rejection> {
    let mut futures = call_context
        .metrom_subgraph_clients
        .iter()
        .map(|(chain_id, subgraph)| {
            subgraph
                .fetch_campaign_ids_by_owner(query.user)
                .map_ok(|ids| {
                    ids.into_iter()
                        .map(|id| (chain_id.clone(), id))
                        .collect::<Vec<(BigUint, Bytes32)>>()
                })
        })
        .collect::<FuturesUnordered<_>>();

    let mut chain_id_campaign_id_tuples = vec![];
    while let Some(res) = futures.next().await {
        let subfilters = res.map_err(|err| {
            warp::reject::custom(ApiError::GetReimboursements(
                query.user,
                GetReimboursementsError::FetchCampaignsByOwner(err),
            ))
        })?;
        chain_id_campaign_id_tuples.extend(subfilters.into_iter());
    }

    let reimboursements = call_context
        .db
        .get_reimboursement_infos(chain_id_campaign_id_tuples)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetReimboursements(
                query.user,
                GetReimboursementsError::FetchReimboursementInfos(err),
            ))
        })?;

    Ok(warp::reply::json(&reimboursements))
}
