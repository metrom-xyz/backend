use std::sync::Arc;

use metrom_commons::{
    api_error,
    types::{address::Address, chain_type::ChainType, serde::SerdeU256},
};
use metrom_resolver_client::ResolveError;
use reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{reject::Rejection, reply::Reply};

use crate::types::call_context::CallContext;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetFungibleAssetDataResponse {
    /// The resolved fungible asset's address
    address: Address,
    /// The resolved fungible asset's name
    name: String,
    /// The resolved fungible asset's symbol
    symbol: String,
    /// The resolved fungible asset's decimals
    decimals: i32,
    #[schema(value_type = String, example = "10000000")]
    /// The value of the fungible asset's total supply
    total_supply: SerdeU256,
    /// The USD value of the fungible asset's total supply
    usd_total_supply: f64,
}

/// Gets fungible asset data.
///
/// Given a chain type, a chain id and an address, gets generic data about a fungible asset.
/// In case the provided data does not identify a valid fungible asset, 404 will be returned.
#[utoipa::path(
    get,
    operation_id = "get-fungible-asset-data-v2",
    path = "/fungible-assets/{chainType}/{chainId}/{address}",
    tag = "Fungible assets",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("address" = String, Path, description = "The address of the fungible asset on the target chain."),
    ),
    responses(
        (
            status = 200,
            description = "Generic info for the fungible asset identified by the provided data.",
            body = GetFungibleAssetDataResponse
        ),
        (
            status = 404,
            description = "The provided data does not identify a valid fungible asset.",
        )
    )
)]
pub async fn get_fungible_asset_data(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    address: Address,
) -> Result<impl Reply, Rejection> {
    let resolved_token = match call_context
        .resolver
        .resolve_priced_token_with_total_supply(chain_type, chain_id, address)
        .await
    {
        Ok(resolved) => resolved,
        Err(err) => {
            println!("{err:?}");
            match err {
                ResolveError::Missing => api_error!(
                    StatusCode::NOT_FOUND,
                    "No fungible asset with address {address} found for chain with type {chain_type} and id {chain_id}"
                ),
                _ => api_error!(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Could not resolve unpriced token with TVL for chain with type {chain_type}, id {chain_id} and address {address}"
                ),
            }
        }
    };

    Ok(warp::reply::json(&GetFungibleAssetDataResponse {
        address,
        symbol: resolved_token.symbol,
        name: resolved_token.name,
        decimals: resolved_token.decimals,
        total_supply: resolved_token.total_supply.into(),
        usd_total_supply: resolved_token.usd_total_supply,
    }))
}
