use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        campaign_target::LiquityV2Target,
        positions::{BaseWeightedPosition, Positions},
    },
};
use metrom_data_sources::traits::{Update, liquity_v2::LiquityV2MintedDebtUpdateEvent};

use crate::{
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, distributor::Distributor, enforce_data_source_ready,
        liquity_v2::process_kpi, process_whitelist_and_blacklist,
    },
    types::campaigns::{
        CampaignProcessor, ProcessCampaignContext, ProcessedBundle, UpdatesProcessor,
    },
};

impl UpdatesProcessor<LiquityV2Target, 1, BaseWeightedPosition, LiquityV2MintedDebtUpdateEvent>
    for Distributor<LiquityV2Target, 1, BaseWeightedPosition>
{
    fn process(&mut self, update: Update<LiquityV2MintedDebtUpdateEvent>) -> anyhow::Result<()> {
        self.distribute(update.timestamp)?;

        let positions = self.positions();

        match update.event {
            LiquityV2MintedDebtUpdateEvent::DebtChange {
                position_id,
                owner,
                delta,
            } => {
                match positions.base_position_by_id(&position_id) {
                    Some(position) => {
                        position.apply_weight_delta_no_negative_weight(delta)?;
                    }
                    None => {
                        let resolved_delta: U256 = delta.try_into().with_context(|| {
                            format!(
                                "Negative delta for new position with id {position_id} for owner {owner}",
                            )
                        })?;

                        positions.insert_base_position(BaseWeightedPosition::new_non_negative(
                            position_id,
                            owner,
                            resolved_delta,
                            None,
                        ));
                    }
                };
            }
            LiquityV2MintedDebtUpdateEvent::TroveTransfer { position_id, to } => {
                if let Some(position) = positions.base_position_by_id(&position_id) {
                    position.owner = to;
                }
            }
        }

        Ok(())
    }

    fn finalize(self) -> anyhow::Result<ProcessedBundle> {
        self.finalize()
    }
}

pub struct DebtLiquityV2Marker;

#[async_trait::async_trait]
impl CampaignProcessor<DebtLiquityV2Marker> for LiquityV2Target {
    async fn process(
        self,
        _: DebtLiquityV2Marker,
        context: ProcessCampaignContext,
    ) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            db,
            distribution_period,
            mut campaign,
            resolver_client,
            data_sources_registry,
            additional_whitelist,
            additional_blacklist,
        } = context;

        let data_source = data_sources_registry.try_get_liquity_v2(chain_type, chain_id, &self.brand).with_context(|| format!("Could not find Liquity v2 data source for brand {} in chain with type {} and id {}", &self.brand, chain_type, chain_id))?;

        enforce_data_source_ready(
            data_source,
            distribution_period.to,
            "Liquity v2",
            &self.brand,
        )
        .await?;

        let positions: Positions<BaseWeightedPosition> =
            if !distribution_period.needs_initialization {
                db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
                    .await?
                    .into()
            } else {
                let campaign_activation_block = resolver_client
                    .resolve_block_at(chain_type, chain_id, campaign.from)
                    .await?;

                let positions = data_source
                    .fetch_minted_debt_positions_at_block(
                        campaign_activation_block.number,
                        self.collateral,
                    )
                    .await?;

                campaign.updated_at = Some(campaign.from);

                positions
            };

        let collateral = self.collateral;

        let processed_kpi = process_kpi(
            db.clone(),
            chain_type,
            chain_id,
            self.brand.clone(),
            collateral,
            distribution_period,
            campaign.specification.as_ref(),
            false,
        )
        .await?;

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
            // only 1 partition supported for this campaign type
            [U256_1_000_000],
            positions,
            Some(processed_kpi),
            whitelist,
            blacklist,
        )
        .await?;

        let updates = data_source
            .fetch_minted_debt_updates_in_range(
                distribution_period.from,
                distribution_period.to,
                collateral,
            )
            .await?;

        for update in updates.into_iter() {
            distributor.process(update)?;
        }

        distributor.finalize()
    }
}
