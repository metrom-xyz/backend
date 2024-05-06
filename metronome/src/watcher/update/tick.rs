use std::collections::HashMap;

use metrom_commons::{Bytes, Campaign, Position, UpdatePositionWeightError};
use thiserror::Error;

use crate::types::TickUpdate;

#[derive(Error, Debug)]
pub enum ProcessTickUpdateError {
    #[error("No resolved pool tick for supposedly active campaign")]
    NoPoolTick,
    #[error("Could not update position weight")]
    UpdatePositionWeight(#[source] UpdatePositionWeightError),
}

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id, update_block = %update.block_number))]
pub fn process_tick_update(
    campaign: &mut Campaign,
    positions: &mut HashMap<Bytes, Position>,
    update: TickUpdate,
) -> Result<(), ProcessTickUpdateError> {
    let current_pool_tick = campaign
        .pool_tick
        .as_ref()
        .ok_or(ProcessTickUpdateError::NoPoolTick)?;

    tracing::debug!(
        current_pool_tick = %current_pool_tick,
        new_tick = %update.new_tick,
        "Updating positions"
    );
    for position in positions.values_mut() {
        if position.is_in_range(&current_pool_tick) {
            position
                .update_weight(&update.block_number)
                .map_err(ProcessTickUpdateError::UpdatePositionWeight)?;
        }
    }

    tracing::debug!(
        current_pool_tick = %current_pool_tick,
        new_tick = %update.new_tick,
        "Updating campaign's pool tick"
    );
    campaign.pool_tick = Some(update.new_tick);

    Ok(())
}
