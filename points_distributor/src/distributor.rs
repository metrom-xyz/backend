use std::{collections::HashMap, time::Duration};

use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

use crate::{
    constants::{DEFAULT_BLACKLISTED_ADDRESSES, MIN_POINTS_DISTRIBUTION},
    types::{
        campaign::{Campaign, DistributionSnapshot},
        positions::{
            BasePosition, BasePositions, ConcentratedLiquidityAmmPoolPosition,
            ConcentratedLiquidityAmmPoolPositions, FullRangeLiquidityAmmPoolPosition, Positions,
            TokenizedVaultUnderlyingPosition,
        },
    },
    utils::{
        ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData, scale_points,
    },
};

pub struct Booster {
    pub positions: HashMap<Address, NaiveDateTime>,
    pub multiplier: f64,
}

pub struct FinalizedDistributions<D, P: TokenizedVaultUnderlyingPosition<D>> {
    pub campaign: Campaign,
    pub data: D,
    pub positions: Positions<D, P>,
    pub distributions: HashMap<Address, f64>,
    pub distribution_snapshots: Vec<DistributionSnapshot>,
}

pub struct Distributor<'a, D, P: TokenizedVaultUnderlyingPosition<D>> {
    campaign: Campaign,
    positions: Positions<D, P>,
    booster: Option<&'a Booster>,
    points_by_owner: HashMap<Address, f64>,
    distribution_snapshots: Vec<DistributionSnapshot>,
    data: D,
    reset_after_assignment: bool,
}

impl<D, P: TokenizedVaultUnderlyingPosition<D>> Distributor<'_, D, P> {
    pub fn distribute_points(&mut self, time: NaiveDateTime) -> anyhow::Result<()> {
        let timestamp = time.and_utc().timestamp();

        for position in self.positions.resolved_active(time, &self.data)? {
            if DEFAULT_BLACKLISTED_ADDRESSES.contains(&position.owner()) {
                continue;
            }
            let accrual_interval =
                (timestamp - position.last_accrued_at().and_utc().timestamp()) as i32;

            let mut accrued_points = 0.0;

            for _ in 0..(accrual_interval / self.campaign.interval_seconds) {
                let mut accrued_in_interval =
                    position.minimum_weight(&self.data).max(0.0) * self.campaign.multiplier;

                let new_accrual_time = position.last_accrued_at()
                    + Duration::from_secs(self.campaign.interval_seconds as u64);

                if let Some(booster) = self.booster
                    && booster
                        .positions
                        .get(&position.owner())
                        .is_some_and(|activation_date| activation_date <= &new_accrual_time)
                {
                    accrued_in_interval *= booster.multiplier;
                }

                if accrued_in_interval >= MIN_POINTS_DISTRIBUTION {
                    self.distribution_snapshots.push(DistributionSnapshot {
                        timestamp: new_accrual_time,
                        account: position.owner(),
                        amount: accrued_in_interval,
                    });
                }

                accrued_points += accrued_in_interval;

                position.set_last_accrued_at(new_accrual_time);

                if self.reset_after_assignment {
                    position.fully_reset();
                } else {
                    position.reset_minimum_weight();
                }
            }

            accrued_points = scale_points(accrued_points);

            if accrued_points < MIN_POINTS_DISTRIBUTION {
                continue;
            }

            *self.points_by_owner.entry(position.owner()).or_default() += accrued_points;
        }

        Ok(())
    }

    pub fn set_data(&mut self, data: D) {
        self.data = data;
    }

    pub fn campaign(&mut self) -> &mut Campaign {
        &mut self.campaign
    }

    pub fn positions_with_data_mut(&mut self) -> (&mut Positions<D, P>, &mut D) {
        (&mut self.positions, &mut self.data)
    }

    pub fn finalize(mut self, time: NaiveDateTime) -> anyhow::Result<FinalizedDistributions<D, P>> {
        self.distribute_points(time)?;

        self.campaign.updated_at = Some(time);

        Ok(FinalizedDistributions {
            campaign: self.campaign,
            data: self.data,
            positions: self.positions,
            distributions: self.points_by_owner,
            distribution_snapshots: self.distribution_snapshots,
        })
    }
}

impl<'a> Distributor<'a, (), BasePosition> {
    pub fn from_base_positions(
        campaign: Campaign,
        positions: BasePositions,
        booster: Option<&'a Booster>,
        reset_after_assignment: bool,
    ) -> Self {
        Self {
            campaign,
            positions,
            booster,
            points_by_owner: HashMap::new(),
            distribution_snapshots: vec![],
            data: (),
            reset_after_assignment,
        }
    }
}

impl<'a>
    Distributor<'a, ConcentratedAmmPoolPositionWeightData, ConcentratedLiquidityAmmPoolPosition>
{
    pub fn from_concentrated_liquidity_amm_pool_positions(
        campaign: Campaign,
        data: ConcentratedAmmPoolPositionWeightData,
        positions: ConcentratedLiquidityAmmPoolPositions,
    ) -> Self {
        Self {
            campaign,
            positions,
            booster: None,
            points_by_owner: HashMap::new(),
            distribution_snapshots: vec![],
            data,
            reset_after_assignment: false,
        }
    }
}

impl<'a> Distributor<'a, FullRangeAmmPoolPositionWeightData, FullRangeLiquidityAmmPoolPosition> {
    pub fn from_full_range_liquidity_amm_pool_positions(
        campaign: Campaign,
        data: FullRangeAmmPoolPositionWeightData,
        positions: Positions<FullRangeAmmPoolPositionWeightData, FullRangeLiquidityAmmPoolPosition>,
    ) -> Self {
        Self {
            campaign,
            positions,
            booster: None,
            points_by_owner: HashMap::new(),
            distribution_snapshots: vec![],
            data,
            reset_after_assignment: false,
        }
    }
}
