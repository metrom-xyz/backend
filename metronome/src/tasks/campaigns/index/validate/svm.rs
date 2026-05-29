use std::sync::Arc;

use alloy::primitives::Bytes;
use anyhow::Context;
use borsh::BorshDeserialize;
use metrom_commons::types::{
    address::Address,
    amm_pool_id::AmmPoolId,
    campaign_kind::CampaignKind,
    campaign_target::{
        AmmPoolLiquidityTarget, CampaignTarget, EmptyTarget, HoldFungibleAssetTarget,
    },
    chain_type::ChainType,
    specification::Specification,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;

use crate::tasks::campaigns::index::validate::commons::{
    validate_amm_pool_liquidity_data, validate_hold_fungible_asset_target,
};

#[derive(BorshDeserialize)]
struct AmmPoolLiquidityData {
    pool_id: [u8; 32],
}

#[derive(BorshDeserialize)]
struct HoldFungibleAssetData {
    asset_address: [u8; 32],
}

pub async fn extract_target(
    data_sources_registry: Arc<DataSourcesRegistry>,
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
        CampaignKind::HoldFungibleAsset => CampaignTarget::HoldFungibleAsset(
            validate_hold_fungible_asset_campaign(
                chain_id,
                data_sources_registry,
                resolver_client,
                data,
            )
            .await
            .context("Could not validate hold fungible asset campaign")?,
        ),
        CampaignKind::Test => CampaignTarget::Empty(EmptyTarget {}),
        CampaignKind::LiquityV2Debt
        | CampaignKind::LiquityV2StabilityPool
        | CampaignKind::GmxV1Liquidity
        | CampaignKind::AaveV3Supply
        | CampaignKind::AaveV3Borrow
        | CampaignKind::AaveV3NetSupply
        | CampaignKind::Odyssey
        | CampaignKind::Erc4626Vault => {
            anyhow::bail!("Target decoding for campaign with kind {kind} is not supported on Solana")
        }
    })
}

async fn validate_amm_pool_liquidity_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    specification: Option<&Specification>,
    data: &Bytes,
) -> anyhow::Result<AmmPoolLiquidityTarget> {
    let decoded = AmmPoolLiquidityData::try_from_slice(data)
        .context("Could not borsh-decode AMM pool liquidity on-chain data")?;
    let pool_id: AmmPoolId = Address::from(decoded.pool_id).into();

    validate_amm_pool_liquidity_data(
        ChainType::Svm,
        chain_id,
        resolver_client,
        specification,
        pool_id,
    )
    .await
    .context("Could not validate AMM pool liquidity data")
}

async fn validate_hold_fungible_asset_campaign(
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<HoldFungibleAssetTarget> {
    let decoded = HoldFungibleAssetData::try_from_slice(data)
        .context("Could not borsh-decode hold fungible asset on-chain data")?;

    validate_hold_fungible_asset_target(
        ChainType::Svm,
        chain_id,
        data_sources_registry,
        resolver_client,
        Address::from(decoded.asset_address),
    )
    .await
    .context("Could not validate hold fungible asset data")
}
