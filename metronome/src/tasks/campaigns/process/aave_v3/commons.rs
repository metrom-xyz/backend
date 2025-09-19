use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::types::{
    aave_v3::AaveV3Target,
    address::Address,
    chain_type::ChainType,
    positions::{BaseWeightedPosition, BaseWeightedPositions},
};
use metrom_data_sources::traits::{Update, aave_v3::AaveV3UpdateEvent};
use tracing::Instrument;

use crate::{
    tasks::campaigns::process::{
        distribution_period::DistributionPeriod,
        distributor::{
            DistributablePosition, Distributor, FinalizedDistributionsBundle, ProcessedKpi,
        },
        updates_processor::UpdatesProcessor,
    },
    types::campaigns::ProcessableTargetedCampaign,
};

impl DistributablePosition<AaveV3Target> for BaseWeightedPosition {
    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(&self, _: &ProcessableTargetedCampaign<AaveV3Target>) -> anyhow::Result<U256> {
        Ok(self.virtual_weight())
    }
}

pub struct BaseProcessor(pub Distributor<AaveV3Target, BaseWeightedPosition>);

impl BaseProcessor {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<AaveV3Target>,
        distribution_period: DistributionPeriod,
        positions: BaseWeightedPositions,
        processed_kpi: Option<ProcessedKpi>,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> Self {
        Self(
            Distributor::new(
                chain_type,
                campaign,
                distribution_period,
                positions,
                processed_kpi,
                whitelist,
                blacklist,
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<AaveV3Target, BaseWeightedPosition, AaveV3UpdateEvent> for BaseProcessor {
    fn process_update(&mut self, update: Update<AaveV3UpdateEvent>) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        let positions = self.0.positions();

        match update.event {
            AaveV3UpdateEvent::LiquidityChange {
                position_id,
                owner,
                delta,
                ..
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

                        positions.insert_base(BaseWeightedPosition::new_non_negative(
                            position_id,
                            owner,
                            resolved_delta,
                            None,
                        ));
                    }
                };
            }
        }

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<FinalizedDistributionsBundle<AaveV3Target, BaseWeightedPosition>> {
        let finalized_bundle = self.0.finalize()?;

        Ok(FinalizedDistributionsBundle {
            campaign: finalized_bundle.campaign,
            distributions: finalized_bundle.distributions,
            kpi_measurement: finalized_bundle.kpi_measurement,
            positions: finalized_bundle.positions,
        })
    }
}
