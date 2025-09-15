use alloy::primitives::I256;
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

use crate::traits::Update;

#[derive(Debug)]
pub struct BridgeUpdateEvent {
    pub account: Address,
    pub delta: I256,
}

#[mockall::automock]
#[async_trait::async_trait]
pub trait BridgeDataSource: Send + Sync + 'static {
    async fn fetch_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        asset: Address,
    ) -> anyhow::Result<Vec<Update<BridgeUpdateEvent>>>;

    async fn fetch_supported_assets(&self) -> anyhow::Result<Vec<Address>>;
}
