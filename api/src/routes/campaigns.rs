use std::num::TryFromIntError;

use metrom_commons::types::{BigUint, GenericRejection};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::types::{CallContext, CampaignInfo};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetCampaignsQuery {
    pub page_size: usize,
    pub page_number: usize,
    pub asc: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    pub campaigns: Vec<CampaignInfo>,
    pub amount: BigUint,
}

pub async fn get_campaigns(
    call_context: CallContext,
    query: GetCampaignsQuery,
) -> Result<impl Reply, Rejection> {
    if query.page_size == 0 || query.page_number < 1 || query.page_size > 20 {
        return Err(warp::reject::custom(GenericRejection));
    }

    let page_size: i32 = query.page_size.try_into().map_err(|err| {
        tracing::error!(
            "Could not convert page size {} to i32: {:?}",
            query.page_size,
            err
        );
        warp::reject::custom(GenericRejection)
    })?;

    let page_number: i32 = query
        .page_number
        .try_into()
        .map_err(|err: TryFromIntError| {
            tracing::error!(
                "Could not convert page number {} to i32: {:?}",
                query.page_number,
                err
            );
            warp::reject::custom(GenericRejection)
        })?;

    let (campaigns_amount, campaign_infos) = call_context
        .db
        .get_paginated_sorted_campaigns_data(
            (page_number - 1) * page_size,
            page_size,
            query.asc.unwrap_or(false),
        )
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch campaigns data from the database: {err:?}");
            warp::reject::custom(GenericRejection)
        })?;

    Ok(warp::reply::json(&Response {
        campaigns: campaign_infos,
        amount: campaigns_amount,
    }))
}
