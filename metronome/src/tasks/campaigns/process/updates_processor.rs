use alloy::primitives::Address;

use super::distributor::FinalizedDistributionsBundle;

#[async_trait::async_trait]
pub trait UpdatesProcessor<G, P, U>: Send + Sync {
    fn process_update(
        &mut self,
        update: U,
        staking_contracts: &[Address],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>;

    fn finalize(
        self: Box<Self>,
    ) -> Result<FinalizedDistributionsBundle<G, P>, Box<dyn std::error::Error + Send + Sync>>;
}
