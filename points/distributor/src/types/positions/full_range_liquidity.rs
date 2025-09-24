use alloy::primitives::{Bytes, I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

use crate::{
    types::positions::{BasePosition, Position, Positions, TokenizedVaultUnderlyingPosition},
    utils::{FullRangeAmmPoolPositionWeightData, full_range_amm_pool_position_weight},
};

#[derive(Debug)]
pub struct FullRangeLiquidityAmmPoolPosition {
    pub base: BasePosition,
    pub liquidity: U256,
}

impl FullRangeLiquidityAmmPoolPosition {
    pub fn new_without_usd_value(
        owner: Address,
        last_accrued_at: NaiveDateTime,
        liquidity: U256,
        tokenized_vault_id: Option<Bytes>,
        data: &FullRangeAmmPoolPositionWeightData,
    ) -> anyhow::Result<Self> {
        let mut position = Self {
            base: BasePosition {
                id: owner.into(),
                owner,
                last_accrued_at,
                weight: 0.0,
                minimum_weight: 0.0,
                tokenized_vault_id,
            },
            liquidity,
        };

        let weight = full_range_amm_pool_position_weight(&position, data)?;
        position.base.weight = weight;
        position.base.minimum_weight = weight;

        Ok(position)
    }
}

impl Position<FullRangeAmmPoolPositionWeightData> for FullRangeLiquidityAmmPoolPosition {
    fn weight(&self, _: &FullRangeAmmPoolPositionWeightData) -> f64 {
        self.base.weight
    }

    fn minimum_weight(&self, _: &FullRangeAmmPoolPositionWeightData) -> f64 {
        self.base.minimum_weight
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

impl TokenizedVaultUnderlyingPosition<FullRangeAmmPoolPositionWeightData>
    for FullRangeLiquidityAmmPoolPosition
{
    type Delta = I256;

    fn id(&self) -> &Bytes {
        &self.base.id
    }

    fn vault_id(&self) -> Option<&Bytes> {
        self.base.tokenized_vault_id.as_ref()
    }

    fn is_active(&self, _: &FullRangeAmmPoolPositionWeightData) -> bool {
        self.base.minimum_weight > 0.0
    }

    fn update_weight(
        &mut self,
        liquidity_delta: Option<Self::Delta>,
        timestamp: NaiveDateTime,
        data: &FullRangeAmmPoolPositionWeightData,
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

            self.base.weight = full_range_amm_pool_position_weight(self, data)?;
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

pub type FullRangeLiquidityAmmPoolPositions =
    Positions<FullRangeAmmPoolPositionWeightData, FullRangeLiquidityAmmPoolPosition>;
