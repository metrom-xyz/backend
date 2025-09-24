use std::{collections::HashMap, sync::Arc};

use alloy::primitives::B256;
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_resolver_client::{PricedToken, Token};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    db::campaigns::CampaignStatus,
    routes::v2,
    types::{AmmPool, CallContext, LiquityV2CollateralWithoutAddress},
};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetCampaignsQuery {
    /// Optionally filters the campaigns by their status.
    #[param(inline)]
    pub status: Option<CampaignStatus>,
    /// Optionally filters the campaigns by their owner.
    pub owner: Option<Address>,
    /// Optionally filters the campaigns by the chain where they live in.
    pub chain_id: Option<i32>,
    /// Optionally filters the campaigns by their targeted dex.
    pub dex: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignsResponse {
    /// The resolved tokens
    #[schema(value_type = HashMap<i32, HashMap<String, Token>>)]
    resolved_tokens: HashMap<i32, HashMap<Address, Token>>,
    /// The resolved priced tokens
    #[schema(value_type = HashMap<i32, HashMap<String, PricedToken>>)]
    resolved_priced_tokens: HashMap<i32, HashMap<Address, PricedToken>>,
    /// The resolved AMM pools
    #[schema(value_type = HashMap<i32, HashMap<String, AmmPool>>)]
    resolved_amm_pools: HashMap<i32, HashMap<AmmPoolId, AmmPool>>,
    /// The resolved Liquity v2 collaterals
    #[schema(value_type = HashMap<i32, HashMap<String, HashMap<Address, LiquityV2CollateralWithoutAddress>>>)]
    resolved_liquity_v2_collaterals:
        HashMap<i32, HashMap<String, HashMap<Address, LiquityV2CollateralWithoutAddress>>>,
    /// The campaigns
    campaigns: Vec<v2::campaigns::ProcessedCampaign>,
}

/// Gets Metrom campaigns.
///
/// Gets all the valid campaigns that have been created in Metrom. Supports optional filtering.
#[utoipa::path(
    get,
    operation_id = "get-campaigns-v1",
    path = "/campaigns",
    tag = "Campaigns",
    params(GetCampaignsQuery),
    responses(
        (status = 200, description = "A list of Metrom campaigns respecting the given filtering rules.", body = CampaignsResponse)
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_campaigns(
    call_context: Arc<CallContext>,
    query: GetCampaignsQuery,
) -> Result<impl Reply, Rejection> {
    let response = unwrap_or_api_error!(
        v2::campaigns::get_campaigns_internal(
            call_context,
            v2::campaigns::GetCampaignsQuery {
                chain_type: Some(ChainType::Evm),
                chain_id: query.chain_id,
                protocol: query.dex,
                status: query.status,
                owner: query.owner,
            },
        )
        .await,
        "Could not fetch campaigns"
    );

    Ok(warp::reply::json(&CampaignsResponse {
        resolved_tokens: unwrap_chain_type_map_evm(response.resolved_tokens),
        resolved_priced_tokens: unwrap_chain_type_map_evm(response.resolved_priced_tokens),
        resolved_amm_pools: unwrap_chain_type_map_evm(response.resolved_amm_pools),
        resolved_liquity_v2_collaterals: unwrap_chain_type_map_evm(
            response.resolved_liquity_v2_collaterals,
        ),
        campaigns: response.campaigns,
    }))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignResponse {
    /// The resolved tokens
    #[schema(value_type = HashMap<i32, HashMap<String, Token>>)]
    resolved_tokens: HashMap<i32, HashMap<Address, Token>>,
    /// The resolved priced tokens
    #[schema(value_type = HashMap<i32, HashMap<String, PricedToken>>)]
    resolved_priced_tokens: HashMap<i32, HashMap<Address, PricedToken>>,
    /// The resolved AMM pools
    #[schema(value_type = HashMap<i32, HashMap<String, AmmPool>>)]
    resolved_amm_pools: HashMap<i32, HashMap<AmmPoolId, AmmPool>>,
    /// The resolved Liquity v2 collaterals
    #[schema(value_type = HashMap<i32, HashMap<String, HashMap<Address, LiquityV2CollateralWithoutAddress>>>)]
    resolved_liquity_v2_collaterals:
        HashMap<i32, HashMap<String, HashMap<Address, LiquityV2CollateralWithoutAddress>>>,
    /// The campaign
    campaign: v2::campaigns::ProcessedCampaign,
}

/// Gets a single Metrom campaign by chain type, chain id and id.
///
/// Gets the Metrom campaign that lives on the given chain and has the given id, if any.
#[utoipa::path(
    get,
    operation_id = "get-campaign-v1",
    path = "/campaigns/{chainId}/{id}",
    tag = "Campaigns",
    params(
        ("chainId" = i32, Path, description = "The id of the chain where the campaign lives on."),
        ("id" = String, Path, description = "The id of the campaign.")
    ),
    responses(
        (status = 200, description = "The campaign that lives on the given chain and has the given id.", body = CampaignResponse)
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_campaign(
    call_context: Arc<CallContext>,
    chain_id: i32,
    id: B256,
) -> Result<impl Reply, Rejection> {
    let response = unwrap_or_api_error!(
        v2::campaigns::get_campaign_internal(call_context, ChainType::Evm, chain_id, id).await,
        "Could not fetch campaign"
    );

    Ok(warp::reply::json(&CampaignResponse {
        resolved_tokens: unwrap_chain_type_map_evm(response.resolved_tokens),
        resolved_priced_tokens: unwrap_chain_type_map_evm(response.resolved_priced_tokens),
        resolved_amm_pools: unwrap_chain_type_map_evm(response.resolved_amm_pools),
        resolved_liquity_v2_collaterals: unwrap_chain_type_map_evm(
            response.resolved_liquity_v2_collaterals,
        ),
        campaign: response.campaign,
    }))
}

fn unwrap_chain_type_map_evm<I>(mut value: ByChainTypeAndId<I>) -> HashMap<i32, I> {
    value.remove(&ChainType::Evm).unwrap_or_default()
}
