use alloy::primitives::I256;
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

use crate::traits::{DataSource, Update};

#[derive(Debug)]
pub struct BridgeUpdateEvent {
    pub account: Address,
    pub delta: I256,
}

#[async_trait::async_trait]
pub trait BridgeDataSource: DataSource {
    async fn fetch_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        asset: Address,
    ) -> anyhow::Result<Vec<Update<BridgeUpdateEvent>>>;

    async fn fetch_supported_assets(&self) -> anyhow::Result<Vec<Address>>;
}

mockall::mock! {
    pub Bridge {}

    #[async_trait::async_trait]
    impl BridgeDataSource for Bridge {
        async fn fetch_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            asset: Address,
        ) -> anyhow::Result<Vec<Update<BridgeUpdateEvent>>>;

        async fn fetch_supported_assets(&self) -> anyhow::Result<Vec<Address>>;
    }

    #[async_trait::async_trait]
    impl DataSource for Bridge {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
