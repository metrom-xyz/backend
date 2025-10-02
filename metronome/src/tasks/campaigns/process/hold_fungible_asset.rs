use std::sync::Arc;

use alloy::{hex::ToHexExt, primitives::U256};
use metrom_commons::types::{
    address::Address,
    chain_type::ChainType,
    hold_fungible_asset::HoldFungibleAssetTarget,
    positions::{BaseWeightedPosition, Positions},
};
use metrom_data_sources::traits::fungible_assets::FungibleAssetsDataSource;
use tracing::Instrument;

use crate::{
    db::UpdatedPositions,
    tasks::campaigns::process::{
        DistributionPeriod, ProcessedWhitelistAndBlacklist, enforce_data_source_ready,
        process_whitelist_and_blacklist,
    },
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::distributor::{DistributablePosition, Distributor};

impl DistributablePosition<HoldFungibleAssetTarget> for BaseWeightedPosition {
    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(
        &self,
        _campaign: &ProcessableTargetedCampaign<HoldFungibleAssetTarget>,
    ) -> anyhow::Result<U256> {
        Ok(self.virtual_weight())
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn process_hold_fungible_asset_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    distribution_period: DistributionPeriod,
    mut campaign: ProcessableTargetedCampaign<HoldFungibleAssetTarget>,
    data_source: &dyn FungibleAssetsDataSource,
) -> anyhow::Result<()> {
    enforce_data_source_ready(
        data_source,
        distribution_period.to,
        "Fungible asset",
        &campaign.target.asset_address.encode_hex_with_prefix(),
    )
    .await?;

    if distribution_period.needs_initialization {
        tracing::info!("Activating campaign with id {}", campaign.id);
        campaign.updated_at = Some(campaign.from);
    };

    let mut assets = vec![campaign.target.asset_address];
    assets.extend(campaign.target.staking_asset_addresses.iter().copied());

    let positions: Positions<BaseWeightedPosition> = data_source
        .fetch_current_positions(assets)
        .in_current_span()
        .await?
        .into();

    let ProcessedWhitelistAndBlacklist {
        whitelist,
        blacklist,
    } = process_whitelist_and_blacklist(
        campaign.specification.as_ref(),
        None,
        Some(campaign.target.staking_asset_addresses.clone()),
    );

    let finalized_updates_bundle = Distributor::new(
        chain_type,
        campaign,
        distribution_period,
        positions,
        None,
        whitelist,
        blacklist,
    )
    .in_current_span()
    .await
    .finalize()?;

    db.save_processed_campaign(
        chain_type,
        chain_id,
        ProcessableCampaign {
            id: finalized_updates_bundle.campaign.id,
            from: finalized_updates_bundle.campaign.from,
            to: finalized_updates_bundle.campaign.to,
            target: ProcessableTarget::HoldFungibleAsset(finalized_updates_bundle.campaign.target),
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::BaseWeighted(finalized_updates_bundle.positions),
        None,
        None,
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
}
