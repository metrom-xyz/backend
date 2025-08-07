use std::sync::Arc;

use metrom_commons::types::chain_type::ChainType;
use warp::{Rejection, Reply};

use crate::{routes::v2, types::CallContext};

/// Gets Liquity v2 collaterals.
///
/// Given a chain id and a Liquity v2 brand, get its supported collaterals.
#[utoipa::path(
    get,
    operation_id = "get-liquity-v2-collaterals-v1",
    path = "/liquity-v2/{chainId}/{brand}/collaterals",
    tag = "Liquity v2",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The Liquity v2 brand."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of collaterals for the specified Liquity v2 brand in the target chain.",
            body = v2::liquity_v2::GetLiquityV2CollateralsResponse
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
    v2::liquity_v2::get_collaterals(call_context, ChainType::Evm, chain_id, brand).await
}
