use std::sync::Arc;

use alloy::primitives::B256;
use metrom_commons::types::chain_type::ChainType;
use warp::{Rejection, Reply};

use crate::{routes::v2, types::CallContext};

/// Gets KPI measurements.
///
/// Given a chain id and an id for a campaign with a KPI attached, returns a list of the KPI
/// measurements that have been performed up until now, if any. The measurements are always aggregated
/// in 30-minute batches.
#[utoipa::path(
    get,
    operation_id = "get-kpi-measurements-v1",
    path = "/kpi-measurements/{chainId}/{campaignId}",
    tag = "KPI measurements",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("campaignId" = String, Path, description = "The id of the targeted campaign."),
        v2::kpi_measurements::Query
    ),
    responses(
        (
            status = 200,
            description = "A full list of KPI measurements that have been performed in the provided time interval.",
            body = v2::kpi_measurements::Response
        )
    ),
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_kpi_measurements(
    call_context: Arc<CallContext>,
    chain_id: i32,
    campaign_id: B256,
    query: v2::kpi_measurements::Query,
) -> Result<impl Reply, Rejection> {
    v2::kpi_measurements::get_kpi_measurements(
        call_context,
        ChainType::Evm,
        chain_id,
        campaign_id,
        query,
    )
    .await
}
