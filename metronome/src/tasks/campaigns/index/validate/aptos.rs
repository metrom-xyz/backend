use std::{collections::HashSet, sync::Arc};

use alloy::primitives::Bytes;
use anyhow::Context;
use bcs::from_bytes;
use metrom_commons::types::{address::Address, campaign_kind::CampaignKind, chain_type::ChainType};
use metrom_resolver_client::ResolverClient;
use serde::Deserialize;
use tracing::Instrument;

use crate::db::indexing::{IndexedAaveV3Target, IndexedTarget};

pub async fn extract_target(
    resolver_client: Arc<ResolverClient>,
    chain_id: i32,
    data: &Bytes,
    kind: CampaignKind,
) -> anyhow::Result<IndexedTarget> {
    Ok(match kind {
        CampaignKind::AmmPoolLiquidity
        | CampaignKind::LiquityV2Debt
        | CampaignKind::LiquityV2StabilityPool
        | CampaignKind::GmxV1Liquidity => {
            anyhow::bail!("Target decoding for campaign with type {kind} is not supported on Aptos")
        }
        CampaignKind::Test => IndexedTarget::Empty,
        CampaignKind::AaveV3Supply => IndexedTarget::AaveV3Supply(
            validate_aave_v3_campaign(chain_id, resolver_client, data)
                .in_current_span()
                .await
                .context("Could not validate Aave v3 supply campaign")?,
        ),
        CampaignKind::AaveV3Borrow => IndexedTarget::AaveV3Borrow(
            validate_aave_v3_campaign(chain_id, resolver_client, data)
                .in_current_span()
                .await
                .context("Could not validate Aave v3 debt campaign")?,
        ),
        CampaignKind::AaveV3NetSupply => IndexedTarget::AaveV3NetSupply(
            validate_aave_v3_campaign(chain_id, resolver_client, data)
                .in_current_span()
                .await
                .context("Could not validate Aave v3 net supply campaign")?,
        ),
    })
}

async fn validate_aave_v3_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<IndexedAaveV3Target> {
    let target = bcs_decode_aave_v3_data(data)?;

    let mut collaterals = HashSet::new();
    collaterals.insert(target.collateral_address);

    resolver_client
        .resolve_aave_v3_collaterals_in_chain_for_brand_and_market(
            ChainType::Aptos,
            chain_id,
            target.brand.clone(),
            target.market_address,
            collaterals,
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not resolve collateral for address {} in market {}",
                target.collateral_address, target.market_address
            )
        })?;

    Ok(target)
}

fn bcs_decode_aave_v3_data(data: &Bytes) -> anyhow::Result<IndexedAaveV3Target> {
    #[derive(Deserialize)]
    struct RawAaveV3Data {
        brand: String,
        market: [u8; 32],
        collateral: [u8; 32],
    }

    let data: RawAaveV3Data = from_bytes(&data.0).context("Could not decode data")?;

    let market_address = Address::B256(data.market.into());
    if market_address.is_zero() {
        anyhow::bail!("Zero address market");
    }

    let collateral_address = Address::B256(data.collateral.into());
    if collateral_address.is_zero() {
        anyhow::bail!("Zero address collateral");
    }

    Ok(IndexedAaveV3Target {
        brand: data.brand,
        market_address,
        collateral_address,
    })
}

#[cfg(test)]
mod test {
    use alloy::hex::FromHex;

    use super::*;

    #[test]
    fn test_aave_v3_data_decoding() {
        let data: Vec<u8> = Vec::from_hex("0x046161766500000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000002").unwrap();
        let data: Bytes = data.into();
        let target = bcs_decode_aave_v3_data(&data).unwrap();
        assert_eq!(target.brand, "aave");
        assert_eq!(
            target.market_address,
            "0x0000000000000000000000000000000000000000000000000000000000000001"
                .parse()
                .unwrap()
        );
        assert_eq!(
            target.collateral_address,
            "0x0000000000000000000000000000000000000000000000000000000000000002"
                .parse()
                .unwrap()
        );
    }
}
