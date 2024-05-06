use std::collections::HashMap;

use metrom_commons::{BigInt, BigUint, Bytes, Campaign, Position, UpdatePositionWeightError};
use num_traits::{CheckedSub, Signed};
use thiserror::Error;

use crate::types::PositionUpdate;

#[derive(Error, Debug)]
pub enum ProcessPositionUpdateError {
    #[error("No resolved pool tick for supposedly active campaign")]
    NoPoolTick,
    #[error("Invalid delta {0}")]
    InvalidDelta(BigInt),
    #[error("Negative update block range")]
    NegativeUpdateBlocksRange,
    #[error("Tried to burn from non existing position")]
    NegativeBurn,
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
    #[error("Could not update position weight")]
    UpdateWeight(#[source] UpdatePositionWeightError),
}

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id, update_block = %update.block_number))]
pub fn process_position_update(
    campaign: &Campaign,
    positions_by_id: &mut HashMap<Bytes, Position>,
    update: PositionUpdate,
) -> Result<(), ProcessPositionUpdateError> {
    let pool_tick = campaign
        .pool_tick
        .as_ref()
        .ok_or(ProcessPositionUpdateError::NoPoolTick)?;

    if let Some(updated_position) = positions_by_id.get_mut(&update.id) {
        tracing::debug!(position_id = %updated_position.id, "Updating previously registered position");

        let delta_uint = BigUint(update.delta.abs().to_biguint().ok_or(
            ProcessPositionUpdateError::InvalidDelta(update.delta.clone()),
        )?);
        if update.delta.is_negative() {
            updated_position.liquidity = BigUint(
                updated_position
                    .liquidity
                    .checked_sub(&delta_uint)
                    .ok_or(ProcessPositionUpdateError::BurnMoreThanAllowed)?,
            );
        } else {
            updated_position.liquidity += delta_uint;
        }

        if updated_position.is_in_range(pool_tick) {
            tracing::debug!(
                position_id = %updated_position.id,
                position_lower_tick = %updated_position.lower_tick,
                position_lower_tick = %updated_position.upper_tick,
                current_pool_tick = %pool_tick,
                "Updating position weight as it currently is in range"
            );
            updated_position
                .update_weight(&update.block_number)
                .map_err(ProcessPositionUpdateError::UpdateWeight)?;
        }

        updated_position.update_block = update.block_number;
    } else {
        let resolved_delta = update
            .delta
            .to_biguint()
            .ok_or(ProcessPositionUpdateError::NegativeBurn)?;

        tracing::debug!(position_id = %update.id, "Adding new position");
        positions_by_id.insert(
            update.id.clone(),
            Position {
                chain_id: campaign.chain_id.clone(),
                campaign_id: campaign.id.clone(),
                id: update.id,
                owner: update.owner,
                lower_tick: update.lower_tick,
                upper_tick: update.upper_tick,
                liquidity: resolved_delta,
                direct: update.direct,
                weight: BigUint::zero(),
                update_block: update.block_number,
            },
        );
    }

    Ok(())
}

#[tracing::instrument(skip_all, fields(end_block_number = %block_number))]
pub fn update_position_weights(
    pool_tick: &BigInt,
    mut positions: Vec<Position>,
    block_number: &BigUint,
) -> Result<Vec<Position>, UpdatePositionWeightError> {
    tracing::debug!(
        amount = positions.len(),
        "Updating positions weights at the end block"
    );
    for position in positions.iter_mut() {
        if position.is_in_range(pool_tick) {
            position.update_weight(block_number)?;
        }
    }

    Ok(positions)
}
