use std::sync::Arc;

use metrom_commons::types::chain_type::ChainType;
use warp::{Rejection, Reply};

use crate::{routes::v2, types::CallContext};

/// Gets GMX v1 collaterals.
///
/// Given a chain id and a GMX v1 brand, get its supported collaterals.
#[utoipa::path(
    get,
    operation_id = "get-gmx-v1-collaterals-v1",
    path = "/gmx-v1/{chainId}/{brand}/collaterals",
    tag = "GMX v1",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The GMX v1 brand."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of collaterals for the specified GMX v1 brand in the target chain.",
            body = v2::gmx_v1::GetGmxV1CollateralsResponse
        )
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_collaterals(
    call_context: Arc<CallContext>,
    chain_id: i32,
    brand: String,
) -> Result<impl Reply, Rejection> {
    v2::gmx_v1::get_collaterals(call_context, ChainType::Evm, chain_id, brand).await
}
