use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, positions::BaseWeightedPositions};

use crate::traits::DataSource;

#[async_trait::async_trait]
pub trait OdysseyDataSource: DataSource {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        strategy_id: i32,
        asset: Address,
    ) -> anyhow::Result<BaseWeightedPositions>;
}

mockall::mock! {
    pub Odyssey {}

    #[async_trait::async_trait]
    impl OdysseyDataSource for Odyssey {
        async fn fetch_positions_at_block(
            &self,
            block_number: i64,
            strategy_id: i32,
            asset: Address,
        ) -> anyhow::Result<BaseWeightedPositions>;
    }

    #[async_trait::async_trait]
    impl DataSource for Odyssey {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
