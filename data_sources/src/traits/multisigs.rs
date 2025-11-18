use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

use crate::traits::DataSource;

#[async_trait::async_trait]
pub trait MultisigsDataSource: DataSource {
    async fn is_multisig(&self, address: Address) -> anyhow::Result<bool>;
}

mockall::mock! {
    pub Multisigs {}

    #[async_trait::async_trait]
    impl MultisigsDataSource for Multisigs {
        async fn is_multisig(&self, asset: Address) -> anyhow::Result<bool>;
    }

    #[async_trait::async_trait]
    impl DataSource for Multisigs {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
