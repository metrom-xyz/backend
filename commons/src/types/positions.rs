mod concentrated_liquidity;

use alloy::primitives::{Address, Bytes, U256};

pub use concentrated_liquidity::{
    AlmStrategy, AlmStrategyPosition, ConcentratedAmmPoolLiquidityPosition,
    ConcentratedAmmPoolLiquidityPositions,
};

#[derive(Debug)]
pub struct BaseWeightedPosition {
    pub id: Bytes,
    pub owner: Address,
    pub weight: U256,
}

#[derive(Debug, Default)]
pub struct BaseWeightedPositions(pub std::collections::HashMap<Bytes, BaseWeightedPosition>);

impl From<Vec<BaseWeightedPosition>> for BaseWeightedPositions {
    fn from(value: Vec<BaseWeightedPosition>) -> Self {
        Self(
            value
                .into_iter()
                .map(|item| (item.id.clone(), item))
                .collect(),
        )
    }
}

impl BaseWeightedPositions {
    pub fn insert(&mut self, position: BaseWeightedPosition) {
        self.0.insert(position.id.clone(), position);
    }

    pub fn by_id(&mut self, id: &Bytes) -> Option<&mut BaseWeightedPosition> {
        self.0.get_mut(id)
    }

    pub fn as_ref_vec(&self) -> Vec<&BaseWeightedPosition> {
        self.0.values().collect()
    }

    pub fn finalize(self) -> Vec<BaseWeightedPosition> {
        self.0.into_values().collect()
    }
}

#[derive(Debug)]
pub enum MixedAmmPoolLiquidityPositions {
    Concentrated(ConcentratedAmmPoolLiquidityPositions),
    FullRange(BaseWeightedPositions),
}
