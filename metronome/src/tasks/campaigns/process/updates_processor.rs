use alloy::primitives::Address;

use crate::types::PoolUpdate;

use super::distributor::FinalizedDistributionsBundle;

#[async_trait::async_trait]
pub trait UpdatesProcessor<G>: Send + Sync {
    fn process_update(
        &mut self,
        update: PoolUpdate,
        staking_contracts: &[Address],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>;

    fn finalize(
        self: Box<Self>,
    ) -> Result<FinalizedDistributionsBundle<G>, Box<dyn std::error::Error + Send + Sync>>;
}
