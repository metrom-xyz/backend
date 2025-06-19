use metrom_commons::types::updates::Update;

use crate::tasks::campaigns::process::distributor::DistributablePosition;

use super::distributor::FinalizedDistributionsBundle;

#[async_trait::async_trait]
pub trait UpdatesProcessor<T, P: DistributablePosition<T>, E>: Send + Sync {
    fn process_update(&mut self, update: Update<E>) -> anyhow::Result<()>;

    fn finalize(self) -> anyhow::Result<FinalizedDistributionsBundle<T, P>>;
}
