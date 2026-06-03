use std::{collections::HashSet, sync::Arc, time::Instant};

use axum::{
    Json,
    extract::{Path, State},
};
use metrom_commons::{
    http::ApiError,
    types::{address::Address, chain_type::ChainType},
};
use metrom_resolver_commons::PricedTokenWithTotalSupply;
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, address)): Path<(ChainType, i32, Address)>,
) -> Result<Json<PricedTokenWithTotalSupply>, ApiError> {
    tracing::info!(%chain_type, chain_id, %address, "fungible_assets route: entered");

    let chain_call_context = call_context
        .by_chain_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
            cause: Some(cause),
        })?;

    let fungible_assets_resolver = chain_call_context
        .resolvers
        .fungible_assets
        .as_ref()
        .ok_or_else(|| ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!(
                "No fungible assets data source configured for chain with type {chain_type} and id {chain_id}"
            ),
            cause: None,
        })?;

    tracing::info!(%chain_type, chain_id, %address, "fungible_assets route: is_asset_supported start");
    let step = Instant::now();
    let supported = fungible_assets_resolver
        .is_asset_supported(address)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not probe fungible assets data source support for asset {address} on chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause),
        })?;
    tracing::info!(
        %chain_type, chain_id, %address, supported,
        elapsed_ms = step.elapsed().as_millis() as u64,
        "fungible_assets route: is_asset_supported done"
    );

    if !supported {
        return Err(ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!(
                "Unsupported fungible asset {address} on chain with type {chain_type} and id {chain_id}"
            ),
            cause: None,
        });
    }

    let mut addresses = HashSet::new();
    addresses.insert(address);

    tracing::info!(%chain_type, chain_id, %address, "fungible_assets route: resolve_priced_with_usd_total_supply start");
    let step = Instant::now();
    let mut resolved = chain_call_context
        .resolvers
        .tokens
        .resolve_priced_with_usd_total_supply(
            addresses,
            &chain_call_context.chain_adapter_client,
            &chain_call_context.resolvers.prices,
        )
        .await?;
    tracing::info!(
        %chain_type, chain_id, %address,
        elapsed_ms = step.elapsed().as_millis() as u64,
        "fungible_assets route: resolve_priced_with_usd_total_supply done"
    );

    let resolved = resolved.remove(&address).ok_or_else(|| ApiError {
        status: StatusCode::NOT_FOUND,
        message: format!(
            "Could not resolve fungible asset {address} on chain with type {chain_type} and id {chain_id}"
        ),
        cause: None,
    })?;

    Ok(Json(resolved))
}
