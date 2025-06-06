use std::collections::HashMap;

use alloy::primitives::{Address, Bytes, U256};
use anyhow::Context;

use crate::{
    constants::U256_1_000_000, types::amm::Amm, utils::uniswap_v3_concentrated_liquidity_token_tvls,
};

#[derive(Debug)]
#[cfg_attr(test, derive(Clone, PartialEq))]
pub struct ConcentratedAmmPoolLiquidityPosition {
    pub id: Bytes,
    pub owner: Address,
    pub liquidity: U256,
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub alm_strategy_id: Option<Bytes>,
}

impl ConcentratedAmmPoolLiquidityPosition {
    pub fn token_tvls(
        &self,
        amm: Amm,
        current_pool_tick: i32,
        current_pool_sqrt_price_x96: U256,
    ) -> anyhow::Result<Option<(U256, U256)>> {
        // TODO: might implement this for Carbon too?
        Ok(match amm {
            Amm::AlgebraIntegral | Amm::UniswapV3 => Some(
                uniswap_v3_concentrated_liquidity_token_tvls(self.lower_tick, self.upper_tick, self.liquidity, current_pool_tick, current_pool_sqrt_price_x96)
                    .context("Could not get concentrated position's token TVLs using the Uniswap v3 algorithm")?
            ),
            Amm::Nuri | Amm::Carbon | Amm::Croc | Amm::Curve | Amm::Velodrome => None
        })
    }
}

#[derive(Debug)]
#[cfg_attr(test, derive(Clone, PartialEq))]
pub struct AlmStrategyPosition {
    pub owner: Address,
    pub liquidity: U256,
    pub strategy_id: Bytes,
}

#[derive(Debug, Default)]
pub struct AlmStrategy {
    pub underlying_positions: HashMap<Bytes, ConcentratedAmmPoolLiquidityPosition>,
    pub positions: HashMap<Address, AlmStrategyPosition>,
}

impl AlmStrategy {
    pub fn insert_underlying_position(&mut self, position: ConcentratedAmmPoolLiquidityPosition) {
        self.underlying_positions
            .insert(position.id.clone(), position);
    }

    pub fn insert_position(&mut self, position: AlmStrategyPosition) {
        self.positions.insert(position.owner, position);
    }

    pub fn underlying_position_by_id(
        &mut self,
        id: &Bytes,
    ) -> Option<&mut ConcentratedAmmPoolLiquidityPosition> {
        self.underlying_positions.get_mut(id)
    }

    pub fn position_by_owner(&mut self, owner: &Address) -> Option<&mut AlmStrategyPosition> {
        self.positions.get_mut(owner)
    }
}

#[derive(Debug, Default)]
pub struct ConcentratedAmmPoolLiquidityPositions {
    pub standalone: HashMap<Bytes, ConcentratedAmmPoolLiquidityPosition>,
    pub alm_strategies: HashMap<Bytes, AlmStrategy>,

    // used to return a references vec in the resolved_positions function
    // to avoid the borrow checker complaining
    resolved_alm_positions: Vec<ConcentratedAmmPoolLiquidityPosition>,
}

impl From<Vec<ConcentratedAmmPoolLiquidityPosition>> for ConcentratedAmmPoolLiquidityPositions {
    fn from(value: Vec<ConcentratedAmmPoolLiquidityPosition>) -> Self {
        let mut out = Self::default();

        for position in value.into_iter() {
            out.insert_concentrated(position);
        }

        out
    }
}

impl ConcentratedAmmPoolLiquidityPositions {
    pub fn insert_concentrated(&mut self, position: ConcentratedAmmPoolLiquidityPosition) {
        if let Some(ref alm_strategy_id) = position.alm_strategy_id {
            self.alm_strategies
                .entry(alm_strategy_id.clone())
                .or_default()
                .insert_underlying_position(position);
        } else {
            self.standalone.insert(position.id.clone(), position);
        }
    }

    pub fn insert_alm_strategy_position(
        &mut self,
        position: AlmStrategyPosition,
    ) -> anyhow::Result<()> {
        if let Some(alm_strategy) = self.alm_strategies.get_mut(&position.strategy_id) {
            alm_strategy.insert_position(position);
        } else {
            anyhow::bail!("Tried to add an ALM strategy position for a non-registered ALM strategy with id {}", position.strategy_id)
        }

        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.standalone.is_empty() && self.alm_strategies.is_empty()
    }

    pub fn alm_strategy_ids(&self) -> Vec<Bytes> {
        self.alm_strategies.keys().cloned().collect()
    }

    pub fn concentrated_position_by_id(
        &mut self,
        id: &Bytes,
    ) -> Option<&mut ConcentratedAmmPoolLiquidityPosition> {
        let standalone = self.standalone.get_mut(id);
        if standalone.is_some() {
            return standalone;
        }

        for alm_strategy in self.alm_strategies.values_mut() {
            let underlying = alm_strategy.underlying_position_by_id(id);
            if underlying.is_some() {
                return underlying;
            }
        }

        None
    }

    pub fn alm_strategy_by_id(&mut self, id: &Bytes) -> Option<&mut AlmStrategy> {
        self.alm_strategies.get_mut(id)
    }

    pub fn resolved_positions(&mut self) -> Vec<&ConcentratedAmmPoolLiquidityPosition> {
        let mut resolved_alm_positions = vec![];

        for (alm_strategy_id, alm_strategy) in self.alm_strategies.iter() {
            let total_alm_strategy_liquidity = alm_strategy
                .positions
                .iter()
                .fold(U256::ZERO, |acc, (_, position)| acc + position.liquidity);

            for (_, alm_position) in alm_strategy.positions.iter() {
                let liquidity_share =
                    alm_position.liquidity * U256_1_000_000 / total_alm_strategy_liquidity;

                for (_, underlying_position) in alm_strategy.underlying_positions.iter() {
                    let owner_bytes: Bytes = alm_position.owner.0.into();

                    resolved_alm_positions.push(ConcentratedAmmPoolLiquidityPosition {
                        id: Bytes::from([alm_strategy_id.clone(), owner_bytes].concat()),
                        owner: alm_position.owner,
                        lower_tick: underlying_position.lower_tick,
                        upper_tick: underlying_position.upper_tick,
                        liquidity: underlying_position.liquidity * liquidity_share / U256_1_000_000,
                        alm_strategy_id: None,
                    });
                }
            }
        }

        self.resolved_alm_positions = resolved_alm_positions;

        let mut out: Vec<&ConcentratedAmmPoolLiquidityPosition> =
            self.standalone.values().collect();
        out.extend(self.resolved_alm_positions.iter());
        out
    }

    pub fn finalize(
        self,
    ) -> (
        Vec<ConcentratedAmmPoolLiquidityPosition>,
        Vec<AlmStrategyPosition>,
    ) {
        let mut concentrated_positions: Vec<ConcentratedAmmPoolLiquidityPosition> =
            self.standalone.into_values().collect();
        let mut alm_strategy_positions = vec![];

        for alm_strategy in self.alm_strategies.into_values() {
            concentrated_positions.extend(alm_strategy.underlying_positions.into_values());
            alm_strategy_positions.extend(alm_strategy.positions.into_values());
        }

        (concentrated_positions, alm_strategy_positions)
    }
}

#[cfg(test)]
mod test {
    use std::str::FromStr;

    use alloy::primitives::{address, ruint};

    use crate::constants::U256_1_000_000;

    use super::*;

    #[test]
    fn test_insert_concentrated_liquidity_position() {
        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        let id = Bytes::from_str("0x01").unwrap();

        let standalone_position = ConcentratedAmmPoolLiquidityPosition {
            id: id.clone(),
            owner: Address::random(),
            lower_tick: 0,
            upper_tick: 10,
            liquidity: U256::ZERO,
            alm_strategy_id: None,
        };
        positions.insert_concentrated(standalone_position.clone());

        assert_eq!(positions.standalone.get(&id).unwrap(), &standalone_position);
        assert_eq!(
            positions.concentrated_position_by_id(&id).unwrap(),
            &standalone_position
        );

        let id = Bytes::from_str("0x02").unwrap();
        let alm_strategy_id = Bytes::from_str("0x03").unwrap();
        let alm_strategy_underlying_position = ConcentratedAmmPoolLiquidityPosition {
            id: id.clone(),
            owner: Address::random(),
            lower_tick: 0,
            upper_tick: 10,
            liquidity: U256::ZERO,
            alm_strategy_id: Some(alm_strategy_id.clone()),
        };
        positions.insert_concentrated(alm_strategy_underlying_position.clone());

        assert_eq!(positions.standalone.get(&id), None);
        assert_eq!(
            positions
                .alm_strategies
                .get(&alm_strategy_id)
                .unwrap()
                .underlying_positions
                .get(&id)
                .unwrap(),
            &alm_strategy_underlying_position
        );
        assert_eq!(
            positions.concentrated_position_by_id(&id).unwrap(),
            &alm_strategy_underlying_position
        );
    }

    #[test]
    fn test_insert_alm_strategy_position() {
        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        let underlying_position_id = Bytes::from_str("0x0122").unwrap();
        let alm_strategy_owner = Address::random();
        let alm_strategy_id = Bytes::from_str("0x01234501").unwrap();

        let underlying_position = ConcentratedAmmPoolLiquidityPosition {
            id: underlying_position_id.clone(),
            owner: Address::random(),
            lower_tick: 0,
            upper_tick: 10,
            liquidity: U256::ZERO,
            alm_strategy_id: Some(alm_strategy_id.clone()),
        };
        positions.insert_concentrated(underlying_position.clone());

        let mut alm_strategy_position = AlmStrategyPosition {
            owner: alm_strategy_owner,
            liquidity: U256::ZERO,
            strategy_id: Bytes::from_str("0x012345").unwrap(),
        };
        assert!(positions
            .insert_alm_strategy_position(alm_strategy_position.clone())
            .is_err());

        alm_strategy_position.strategy_id = alm_strategy_id.clone();
        positions
            .insert_alm_strategy_position(alm_strategy_position.clone())
            .unwrap();

        let alm_strategy = positions.alm_strategies.get(&alm_strategy_id).unwrap();

        assert_eq!(
            alm_strategy
                .underlying_positions
                .get(&underlying_position_id)
                .unwrap(),
            &underlying_position
        );
        assert_eq!(
            alm_strategy.positions.get(&alm_strategy_owner).unwrap(),
            &alm_strategy_position
        );
    }

    #[test]
    fn test_resolved_positions() {
        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        let first_alm_strategy_owner = address!("0x0000000000000000000000000000000000000001");
        let second_alm_strategy_owner = address!("0x0000000000000000000000000000000000000002");
        let alm_strategy_id = Bytes::from_str("0x01234501").unwrap();

        let standalone_position = ConcentratedAmmPoolLiquidityPosition {
            id: Bytes::from_str("0x01").unwrap(),
            owner: Address::random(),
            lower_tick: 10,
            upper_tick: 20,
            liquidity: U256_1_000_000,
            alm_strategy_id: None,
        };

        // standalone position
        positions.insert_concentrated(standalone_position.clone());

        // underlying and alm positions
        positions.insert_concentrated(ConcentratedAmmPoolLiquidityPosition {
            id: Bytes::from_str("0x02").unwrap(),
            owner: Address::random(),
            lower_tick: 0,
            upper_tick: 10,
            liquidity: U256_1_000_000,
            alm_strategy_id: Some(alm_strategy_id.clone()),
        });
        positions
            .insert_alm_strategy_position(AlmStrategyPosition {
                owner: first_alm_strategy_owner,
                liquidity: ruint::uint!(200_000_U256),
                strategy_id: alm_strategy_id.clone(),
            })
            .unwrap();
        positions
            .insert_alm_strategy_position(AlmStrategyPosition {
                owner: second_alm_strategy_owner,
                liquidity: ruint::uint!(800_000_U256),
                strategy_id: alm_strategy_id.clone(),
            })
            .unwrap();

        let resolved_positions = positions.resolved_positions();

        assert_eq!(resolved_positions.len(), 3);
        assert_eq!(resolved_positions.get(0).unwrap(), &&standalone_position);

        let first_alm_strategy_owner_bytes: Bytes = first_alm_strategy_owner.0.into();
        let expected_first_owner_position = ConcentratedAmmPoolLiquidityPosition {
            id: Bytes::from([alm_strategy_id.clone(), first_alm_strategy_owner_bytes].concat()),
            owner: first_alm_strategy_owner,
            lower_tick: 0,
            upper_tick: 10,
            liquidity: ruint::uint!(200_000_U256),
            alm_strategy_id: None,
        };

        let second_alm_strategy_owner_bytes: Bytes = second_alm_strategy_owner.0.into();
        let expected_second_owner_position = ConcentratedAmmPoolLiquidityPosition {
            id: Bytes::from([alm_strategy_id.clone(), second_alm_strategy_owner_bytes].concat()),
            owner: second_alm_strategy_owner,
            lower_tick: 0,
            upper_tick: 10,
            liquidity: ruint::uint!(800_000_U256),
            alm_strategy_id: None,
        };

        // we do this because the alm positions are returned in pseudo-casual order apparently
        let first_alm_position = resolved_positions.get(1).unwrap();
        if first_alm_position.owner == first_alm_strategy_owner {
            assert_eq!(first_alm_position, &&expected_first_owner_position);
            assert_eq!(
                resolved_positions.get(2).unwrap(),
                &&expected_second_owner_position
            );
        } else {
            assert_eq!(first_alm_position, &&expected_second_owner_position);
            assert_eq!(
                resolved_positions.get(2).unwrap(),
                &&expected_first_owner_position
            );
        }
    }
}
