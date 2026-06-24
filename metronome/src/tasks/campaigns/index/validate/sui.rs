use std::sync::Arc;

use alloy::primitives::Bytes;
use anyhow::Context;
use bcs::from_bytes;
use metrom_commons::types::{
    address::Address,
    amm_pool_id::AmmPoolId,
    campaign_kind::CampaignKind,
    campaign_target::{AmmPoolLiquidityTarget, CampaignTarget, EmptyTarget},
    chain_type::ChainType,
    specification::Specification,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use serde::Deserialize;

use crate::tasks::campaigns::index::validate::commons::validate_amm_pool_liquidity_data;

pub async fn extract_target(
    _data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    chain_id: i32,
    specification: Option<&Specification>,
    data: &Bytes,
    kind: CampaignKind,
) -> anyhow::Result<CampaignTarget> {
    Ok(match kind {
        CampaignKind::AmmPoolLiquidity => CampaignTarget::AmmPoolLiquidity(
            validate_amm_pool_liquidity_campaign(chain_id, resolver_client, specification, data)
                .await
                .context("Could not validate AMM pool liquidity campaign")?,
        ),
        CampaignKind::Test => CampaignTarget::Empty(EmptyTarget {}),
        _ => anyhow::bail!("Target decoding for campaign with kind {kind} is not supported on Sui"),
    })
}

async fn validate_amm_pool_liquidity_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    specification: Option<&Specification>,
    data: &Bytes,
) -> anyhow::Result<AmmPoolLiquidityTarget> {
    let pool_id = bcs_decode_amm_pool_id(data).context("Could not decode AMM pool id")?;

    validate_amm_pool_liquidity_data(
        ChainType::Sui,
        chain_id,
        resolver_client,
        specification,
        pool_id,
    )
    .await
    .context("Could not validate AMM pool liquidity data")
}

fn bcs_decode_amm_pool_id(data: &Bytes) -> anyhow::Result<AmmPoolId> {
    #[derive(Deserialize)]
    struct RawAmmPoolLiquidityData {
        pool_id: [u8; 32],
    }

    let data: RawAmmPoolLiquidityData = from_bytes(&data.0).context("Could not decode data")?;

    Ok(Address::B256(data.pool_id.into()).into())
}
