use crate::types::positions::{BaseWeightedPositions, ConcentratedAmmPoolLiquidityPositions};

#[derive(Debug)]
pub enum MixedAmmPoolLiquidityPositions {
    Concentrated(ConcentratedAmmPoolLiquidityPositions),
    FullRange(BaseWeightedPositions),
}
