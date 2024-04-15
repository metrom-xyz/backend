use std::collections::HashMap;

use num_traits::{CheckedSub, Signed};
use thiserror::Error;

use crate::types::{
    BigInt, BigUint, Campaign, Position, PositionUpdate, UpdatePositionWeightError,
};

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

#[tracing::instrument(skip_all, fields(campaign_address = %campaign.address, update_block = %update.block_number))]
pub fn process_position_update(
    campaign: &Campaign,
    positions_by_subgraph_id: &mut HashMap<Vec<u8>, Position>,
    update: PositionUpdate,
) -> Result<(), ProcessPositionUpdateError> {
    let pool_tick = campaign
        .pool_tick
        .as_ref()
        .ok_or(ProcessPositionUpdateError::NoPoolTick)?;

    if let Some(updated_position) = positions_by_subgraph_id.get_mut(&update.subgraph_id) {
        tracing::debug!("Updating previously registered position");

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
            tracing::debug!("Updating position weight as it currently is in range");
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

        tracing::debug!("Adding new position");
        positions_by_subgraph_id.insert(
            update.subgraph_id.clone(),
            Position {
                chain_id: campaign.chain_id.clone(),
                campaign_address: campaign.address,
                subgraph_id: update.subgraph_id,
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

#[tracing::instrument(skip_all, fields(end_block = %block_number))]
pub fn update_position_weights(
    pool_tick: &BigInt,
    mut positions: Vec<Position>,
    block_number: &BigUint,
) -> Result<Vec<Position>, UpdatePositionWeightError> {
    tracing::debug!(
        amount = positions.len(),
        "Updating campaign positions to final state as the campaign ended"
    );
    for position in positions.iter_mut() {
        if position.is_in_range(pool_tick) {
            position.update_weight(block_number)?;
        }
    }

    Ok(positions)
}
