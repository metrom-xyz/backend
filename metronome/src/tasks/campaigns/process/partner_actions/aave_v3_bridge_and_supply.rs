use alloy::primitives::{Bytes, I256, U256};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        campaign_target::{AaveV3BridgeAndSupplyTarget, CampaignTarget},
        positions::{BridgedWeightedPosition, BridgedWeightedPositions},
    },
};
use metrom_data_sources::traits::{Update, aave_v3::AaveV3UpdateEvent, bridge::BridgeUpdateEvent};

use crate::{
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, distributor::Distributor, enforce_data_source_ready,
        process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, ProcessCampaignContext,
        ProcessedBundle, StoreableCampaignTarget, UpdatesProcessor,
    },
};

enum UnifiedUpdate {
    Bridge(BridgeUpdateEvent),
    Supply(AaveV3UpdateEvent),
}

impl DistributablePosition<AaveV3BridgeAndSupplyTarget, 1> for BridgedWeightedPosition {
    fn weights(
        &self,
        _: &Campaign,
        goal: &AaveV3BridgeAndSupplyTarget,
        _: [U256; 1],
    ) -> anyhow::Result<[U256; 1]> {
        Ok([self.weight(
            goal.boosting_factor
                .context("No boosting factor in target")?,
        )])
    }
}

impl UpdatesProcessor<AaveV3BridgeAndSupplyTarget, 1, BridgedWeightedPosition, UnifiedUpdate>
    for Distributor<AaveV3BridgeAndSupplyTarget, 1, BridgedWeightedPosition>
{
    fn process(&mut self, update: Update<UnifiedUpdate>) -> anyhow::Result<()> {
        self.distribute(update.timestamp)?;

        let positions = self.positions();

        match update.event {
            UnifiedUpdate::Bridge(event) => {
                let id: Bytes = event.account.as_slice().to_vec().into();

                match positions.base_position_by_id(&id) {
                    Some(position) => {
                        position.apply_bridge_delta(event.delta);
                    }
                    None => {
                        positions.insert_base_position(BridgedWeightedPosition::new(
                            event.account.into(),
                            event.account,
                            event.delta,
                            I256::ZERO,
                            I256::ZERO,
                        ));
                    }
                };
            }
            UnifiedUpdate::Supply(event) => match event {
                AaveV3UpdateEvent::LiquidityChange {
                    position_id: _,
                    owner,
                    delta,
                    ..
                } => {
                    let id: Bytes = owner.as_slice().to_vec().into();

                    match positions.base_position_by_id(&id) {
                        Some(position) => {
                            position.apply_supply_delta(delta);
                        }
                        None => {
                            positions.insert_base_position(BridgedWeightedPosition::new(
                                owner.into(),
                                owner,
                                I256::ZERO,
                                I256::ZERO,
                                delta,
                            ));
                        }
                    };
                }
            },
        }

        Ok(())
    }

    fn finalize(self) -> anyhow::Result<ProcessedBundle> {
        self.finalize()
    }
}

impl StoreableCampaignTarget for AaveV3BridgeAndSupplyTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }
}

#[async_trait::async_trait]
impl CampaignProcessor<()> for AaveV3BridgeAndSupplyTarget {
    async fn process(
        self,
        _: (),
        context: ProcessCampaignContext,
    ) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            db,
            distribution_period,
            mut campaign,
            data_sources_registry,
            resolver_client,
            additional_whitelist,
            additional_blacklist,
        } = context;

        let aave_v3_data_source = data_sources_registry.try_get_aave_v3(chain_type, chain_id, &self.aave_v3_brand).with_context(|| format!("Could not get Aave v3 data source for brand {} in chain with type {} and id {}", &self.aave_v3_brand, chain_type, chain_id))?;
        let bridge_data_source = data_sources_registry
            .try_get_bridge(chain_type, chain_id, &self.bridge_brand)
            .with_context(|| {
                format!(
                    "Could not get bridge data source for brand {} in chain with type {} and id {}",
                    &self.bridge_brand, chain_type, chain_id
                )
            })?;

        enforce_data_source_ready(
            aave_v3_data_source,
            distribution_period.to,
            "Aave v3",
            &self.aave_v3_brand,
        )
        .await?;
        enforce_data_source_ready(
            aave_v3_data_source,
            distribution_period.to,
            "Bridge",
            &self.bridge_brand,
        )
        .await?;

        let positions: BridgedWeightedPositions = if !distribution_period.needs_initialization {
            db.get_campaign_bridged_weighted_positions(chain_type, chain_id, campaign.id)
                .await?
                .into()
        } else {
            let campaign_activation_block = resolver_client
                .resolve_block_at(chain_type, chain_id, campaign.from)
                .await?;

            let raw_positions = aave_v3_data_source
                .fetch_supply_positions_at_block(
                    campaign_activation_block.number,
                    self.aave_v3_market,
                    self.aave_v3_collateral,
                )
                .await?;

            let mut positions = vec![];

            for raw_position in raw_positions.standalone.into_values() {
                positions.push(BridgedWeightedPosition::new(
                    raw_position.owner.into(),
                    raw_position.owner,
                    I256::ZERO,
                    I256::ZERO,
                    raw_position.weight(),
                ));
            }

            campaign.updated_at = Some(campaign.from);

            positions.into()
        };

        let market_address = self.aave_v3_market;
        let collateral_address = self.aave_v3_collateral;

        let ProcessedWhitelistAndBlacklist {
            whitelist,
            blacklist,
        } = process_whitelist_and_blacklist(
            campaign.specification.as_ref(),
            additional_whitelist.clone(),
            additional_blacklist.clone(),
        );

        let mut distributor = Distributor::new(
            chain_type,
            campaign,
            self,
            distribution_period,
            // just one partition, i.e. no partitioning supported for this campaign type
            [U256_1_000_000],
            positions,
            None,
            whitelist,
            blacklist,
        )
        .await?;

        let mut updates: Vec<Update<UnifiedUpdate>> = bridge_data_source
            .fetch_updates_in_range(
                distribution_period.from,
                distribution_period.to,
                collateral_address,
            )
            .await?
            .into_iter()
            .map(|update| Update {
                id: update.id,
                timestamp: update.timestamp,
                event: UnifiedUpdate::Bridge(update.event),
            })
            .collect();

        updates.extend(
            aave_v3_data_source
                .fetch_supply_updates_in_range(
                    distribution_period.from,
                    distribution_period.to,
                    market_address,
                    collateral_address,
                )
                .await?
                .into_iter()
                .map(|update| Update {
                    id: update.id,
                    timestamp: update.timestamp,
                    event: UnifiedUpdate::Supply(update.event),
                }),
        );
        updates.sort_by_key(|update| update.timestamp);

        for update in updates.into_iter() {
            distributor.process(update)?;
        }

        distributor.finalize()
    }
}
