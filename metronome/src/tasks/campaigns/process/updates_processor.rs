pub mod concentrated_liquidity;
pub mod full_range_liquidity;

use alloy::primitives::Address;

use crate::types::PoolUpdate;

use super::distributor::FinalizedDistributionsBundle;

#[async_trait::async_trait]
pub trait UpdatesProcessor: Send + Sync {
    fn process_update(
        &mut self,
        update: PoolUpdate,
        staking_contracts: &[Address],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>;

    fn finalize(
        self: Box<Self>,
    ) -> Result<FinalizedDistributionsBundle, Box<dyn std::error::Error + Send + Sync>>;
}
