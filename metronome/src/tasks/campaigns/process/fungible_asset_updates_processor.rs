use std::collections::HashSet;

use alloy::primitives::I256;
use anyhow::Context;
use metrom_commons::types::{address::Address, positions::BaseWeightedPosition};
use metrom_data_sources::traits::{Update, fungible_assets::FungibleAssetUpdateEvent};

use crate::{
    tasks::campaigns::process::distributor::Distributor,
    types::campaigns::{
        DistributablePosition, ProcessableCampaignTarget, ProcessedBundle, UpdatesProcessor,
    },
};

pub struct FungibleAssetUpdatesProcessor<T: ProcessableCampaignTarget>
where
    BaseWeightedPosition: DistributablePosition<T, 1>,
{
    distributor: Distributor<T, 1, BaseWeightedPosition>,
    tracked: HashSet<Address>,
}

impl<T: ProcessableCampaignTarget> FungibleAssetUpdatesProcessor<T>
where
    BaseWeightedPosition: DistributablePosition<T, 1>,
{
    pub fn new(
        distributor: Distributor<T, 1, BaseWeightedPosition>,
        tracked: HashSet<Address>,
    ) -> Self {
        Self {
            distributor,
            tracked,
        }
    }
}

impl<T> UpdatesProcessor<T, 1, BaseWeightedPosition, FungibleAssetUpdateEvent>
    for FungibleAssetUpdatesProcessor<T>
where
    T: ProcessableCampaignTarget + Send + Sync,
    BaseWeightedPosition: DistributablePosition<T, 1>,
{
    fn process(&mut self, update: Update<FungibleAssetUpdateEvent>) -> anyhow::Result<()> {
        self.distributor.distribute(update.timestamp)?;

        let positions = self.distributor.positions();
        match update.event {
            FungibleAssetUpdateEvent::Transfer { from, to, value } => {
                let delta = I256::try_from(value)
                    .with_context(|| format!("Transfer value {value} overflows I256"))?;

                let from_id = from.into();
                if let Some(pos) = positions.base_position_by_id(&from_id) {
                    pos.apply_weight_delta_no_negative_weight(-delta).ok();
                }

                if !self.tracked.contains(&to) {
                    return Ok(());
                }

                let to_id = to.into();
                match positions.base_position_by_id(&to_id) {
                    Some(pos) => {
                        pos.apply_weight_delta_no_negative_weight(delta).ok();
                    }
                    None => {
                        positions.insert_base_position(BaseWeightedPosition::new_non_negative(
                            to_id, to, value, None,
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn finalize(self) -> anyhow::Result<ProcessedBundle> {
        self.distributor.finalize()
    }
}
