mod concentrated_liquidity;

use alloy::primitives::{Address, Bytes, U256};

pub use concentrated_liquidity::{
    AlmStrategy, AlmStrategyPosition, ConcentratedAmmPoolLiquidityPosition,
    ConcentratedAmmPoolLiquidityPositions,
};

macro_rules! impl_base_positions_by_owner {
    ($name:ident, $inner:ty) => {
        #[derive(Debug, Default)]
        pub struct $name(pub std::collections::HashMap<Address, $inner>);

        impl From<Vec<$inner>> for $name {
            fn from(value: Vec<$inner>) -> Self {
                Self(value.into_iter().map(|item| (item.owner, item)).collect())
            }
        }

        impl $name {
            pub fn insert(&mut self, position: $inner) {
                self.0.insert(position.owner, position);
            }

            pub fn by_owner(&mut self, owner: &Address) -> Option<&mut $inner> {
                self.0.get_mut(owner)
            }

            pub fn as_ref_vec(&self) -> Vec<&$inner> {
                self.0.values().collect()
            }

            pub fn finalize(self) -> Vec<$inner> {
                self.0.into_values().collect()
            }
        }
    };
}

#[derive(Debug)]
pub struct FullRangeAmmPoolLiquidityPosition {
    pub owner: Address,
    pub liquidity: U256,
}

impl_base_positions_by_owner!(
    FullRangeAmmPoolLiquidityPositions,
    FullRangeAmmPoolLiquidityPosition
);

macro_rules! impl_base_positions_by_id {
    ($name:ident, $inner:ty) => {
        #[derive(Debug, Default)]
        pub struct $name(pub std::collections::HashMap<Bytes, $inner>);

        impl From<Vec<$inner>> for $name {
            fn from(value: Vec<$inner>) -> Self {
                Self(
                    value
                        .into_iter()
                        .map(|item| (item.id.clone(), item))
                        .collect(),
                )
            }
        }

        impl $name {
            pub fn insert(&mut self, position: $inner) {
                self.0.insert(position.id.clone(), position);
            }

            pub fn by_id(&mut self, id: &Bytes) -> Option<&mut $inner> {
                self.0.get_mut(id)
            }

            pub fn as_ref_vec(&self) -> Vec<&$inner> {
                self.0.values().collect()
            }

            pub fn finalize(self) -> Vec<$inner> {
                self.0.into_values().collect()
            }
        }
    };
}

#[derive(Debug)]
pub struct LiquityV2DebtPosition {
    pub id: Bytes,
    pub owner: Address,
    pub debt: U256,
}

impl_base_positions_by_id!(LiquityV2DebtPositions, LiquityV2DebtPosition);

#[derive(Debug)]
pub enum MixedAmmPoolLiquidityPositions {
    Concentrated(ConcentratedAmmPoolLiquidityPositions),
    FullRange(FullRangeAmmPoolLiquidityPositions),
}
