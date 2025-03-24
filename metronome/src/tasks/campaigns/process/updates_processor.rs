use metrom_commons::types::updates::Update;

use super::distributor::FinalizedDistributionsBundle;

#[async_trait::async_trait]
pub trait UpdatesProcessor<G, P, E>: Send + Sync {
    fn process_update(&mut self, update: Update<E>) -> anyhow::Result<()>;

    fn finalize(self) -> anyhow::Result<FinalizedDistributionsBundle<G, P>>;
}
