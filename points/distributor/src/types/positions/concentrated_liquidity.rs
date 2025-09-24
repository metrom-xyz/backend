use alloy::primitives::{Bytes, I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

use crate::{
    types::positions::{BasePosition, Position, Positions, TokenizedVaultUnderlyingPosition},
    utils::{ConcentratedAmmPoolPositionWeightData, concentrated_amm_pool_position_weight},
};

#[derive(Debug)]
pub struct ConcentratedLiquidityAmmPoolPosition {
    pub base: BasePosition,
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub liquidity: U256,
}

impl ConcentratedLiquidityAmmPoolPosition {
    #[allow(clippy::too_many_arguments)]
    pub fn new_without_usd_value(
        id: Bytes,
        owner: Address,
        last_accrued_at: NaiveDateTime,
        lower_tick: i32,
        upper_tick: i32,
        liquidity: U256,
        tokenized_vault_id: Option<Bytes>,
        data: &ConcentratedAmmPoolPositionWeightData,
    ) -> anyhow::Result<Self> {
        let mut position = Self {
            base: BasePosition {
                id,
                owner,
                last_accrued_at,
                weight: 0.0,
                minimum_weight: 0.0,
                tokenized_vault_id,
            },
            lower_tick,
            upper_tick,
            liquidity,
        };

        let weight = concentrated_amm_pool_position_weight(&position, data)?;
        position.base.weight = weight;
        position.base.minimum_weight = weight;

        Ok(position)
    }

    fn weight_multiplier(&self, data: &ConcentratedAmmPoolPositionWeightData) -> f64 {
        if let Some(ref price_range) = data.price_range {
            let lower_bound = price_range.from.max(self.lower_tick);
            let upper_bound = price_range.to.min(self.upper_tick);

            if self.lower_tick >= price_range.from && self.upper_tick <= price_range.to {
                // the position is fully in the incentivized range, return its full weight
                1.0
            } else if self.upper_tick <= price_range.from
                || self.lower_tick >= price_range.to
                || lower_bound > upper_bound
            {
                // the position is completely outside the incentivized range, nullify it
                0.0
            } else {
                // the position is only partially in the incentivized range, its weight multiplier will have
                // to be < 1, and its weight reduced
                let intersecting_range = (upper_bound - lower_bound) as f64;
                let full_range = (self.upper_tick - self.lower_tick) as f64;
                intersecting_range / full_range
            }
        } else {
            1.0
        }
    }
}

impl Position<ConcentratedAmmPoolPositionWeightData> for ConcentratedLiquidityAmmPoolPosition {
    fn weight(&self, data: &ConcentratedAmmPoolPositionWeightData) -> f64 {
        self.base.weight * self.weight_multiplier(data)
    }

    fn minimum_weight(&self, data: &ConcentratedAmmPoolPositionWeightData) -> f64 {
        self.base.minimum_weight * self.weight_multiplier(data)
    }

    fn owner(&self) -> Address {
        self.base.owner
    }

    fn last_accrued_at(&self) -> NaiveDateTime {
        self.base.last_accrued_at
    }

    fn set_last_accrued_at(&mut self, value: NaiveDateTime) {
        self.base.last_accrued_at = value;
    }

    fn fully_reset(&mut self) {
        self.base.weight = 0.0;
        self.base.minimum_weight = 0.0;
    }

    fn reset_minimum_weight(&mut self) {
        self.base.minimum_weight = self.base.weight;
    }
}

impl TokenizedVaultUnderlyingPosition<ConcentratedAmmPoolPositionWeightData>
    for ConcentratedLiquidityAmmPoolPosition
{
    type Delta = I256;

    fn id(&self) -> &Bytes {
        self.base.id()
    }

    fn vault_id(&self) -> Option<&Bytes> {
        self.base.vault_id()
    }

    fn is_active(&self, data: &ConcentratedAmmPoolPositionWeightData) -> bool {
        self.base.minimum_weight > 0.0
            && self.lower_tick <= data.amm_pool.tick
            && self.upper_tick >= data.amm_pool.tick
    }

    fn update_weight(
        &mut self,
        liquidity_delta: Option<Self::Delta>,
        timestamp: NaiveDateTime,
        data: &ConcentratedAmmPoolPositionWeightData,
    ) -> anyhow::Result<()> {
        let previous_weight = self.base.weight;

        if let Some(liquidity_delta) = liquidity_delta {
            let absolute_delta: U256 = liquidity_delta
                .abs()
                .try_into()
                .with_context(|| format!("Invalid liquidity delta {liquidity_delta}"))?;

            if liquidity_delta.is_negative() {
                self.liquidity = self
                    .liquidity
                    .checked_sub(absolute_delta)
                    .with_context(|| {
                        format!(
                            "Removed more than allowed on position owned by {} (has {}, removed {})",
                            self.base.owner, self.liquidity, absolute_delta
                        )
                    })?;
            } else {
                self.liquidity += absolute_delta;
            }

            self.base.weight = concentrated_amm_pool_position_weight(self, data)?;
        }

        if previous_weight == 0.0 && self.base.weight > 0.0 {
            // the position is now ready to accrue points
            // again, let's reset every counter
            self.base.minimum_weight = self.base.weight;
            self.base.last_accrued_at = timestamp;
        } else if self.base.weight < self.base.minimum_weight {
            self.base.minimum_weight = self.base.weight;
        }

        Ok(())
    }
}

pub type ConcentratedLiquidityAmmPoolPositions =
    Positions<ConcentratedAmmPoolPositionWeightData, ConcentratedLiquidityAmmPoolPosition>;
