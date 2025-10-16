use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::{
    primitives::{B256, U256},
    sol_types::SolCall,
};
use metrom_commons::unwrap_or_api_error;
use reqwest::StatusCode;
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::{
    types::{
        context::CallContext,
        contracts::{Metrom::resolvedReimbursementFeeByCampaignCall, Multicall3::Call3},
    },
    utils::decode_vector_query,
};

#[derive(Deserialize)]
pub struct FetchReimbursementFeesQuery {
    campaign_ids: String,
}

pub async fn fetch_reimbursement_fees(
    call_context: Arc<CallContext>,
    chain_id: i32,
    query: FetchReimbursementFeesQuery,
) -> Result<impl Reply, Rejection> {
    let chain_context = unwrap_or_api_error!(
        call_context.chain_context.get(&chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with id {chain_id}"
    );

    let campaign_ids: HashSet<B256> = unwrap_or_api_error!(
        decode_vector_query(query.campaign_ids.clone()),
        StatusCode::BAD_REQUEST,
        "Could not decode campaign ids {}",
        query.campaign_ids
    );

    let mut calls = vec![];
    for id in campaign_ids.iter() {
        calls.push(Call3 {
            target: *chain_context.metrom.address(),
            callData: resolvedReimbursementFeeByCampaignCall::new((*id,))
                .abi_encode()
                .into(),
            allowFailure: false,
        });
    }

    let raw_resolved_fees = unwrap_or_api_error!(
        chain_context.multicall3.aggregate3(calls).call().await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not fetch resolved fees using multicall"
    );

    let mut campaign_ids_iter = campaign_ids.into_iter();

    let mut resolved_fees = HashMap::new();
    for raw_resolved_fee in raw_resolved_fees.into_iter() {
        let campaign_id = unwrap_or_api_error!(
            campaign_ids_iter.next(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "No next campaign id, something is inconsistent"
        );

        let raw = unwrap_or_api_error!(
            resolvedReimbursementFeeByCampaignCall::abi_decode_returns_validate(
                &raw_resolved_fee.returnData,
            ),
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not ABI-decode resolved fee response"
        )
        .resolved;

        let resolved_fee: U256 = unwrap_or_api_error!(
            raw.try_into(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not convert u32 to u256 resolved reimbursement fee"
        );

        resolved_fees.insert(campaign_id, resolved_fee);
    }

    Ok(warp::reply::json(&resolved_fees))
}
