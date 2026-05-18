use std::{sync::Arc, time::Duration};

use metrom_commons::types::address::Address;
use metrom_data_sources::traits::fungible_assets::FungibleAssetsDataSource;
use moka::future::Cache;

pub struct FungibleAssetsResolver {
    data_source: Arc<dyn FungibleAssetsDataSource>,
    support_cache: Cache<Address, bool>,
}

impl FungibleAssetsResolver {
    pub fn new(data_source: Arc<dyn FungibleAssetsDataSource>, cache_ttl: Duration) -> Self {
        Self {
            data_source,
            support_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
        }
    }

    pub async fn is_asset_supported(&self, asset: Address) -> anyhow::Result<bool> {
        if let Some(cached) = self.support_cache.get(&asset).await {
            return Ok(cached);
        }

        let supported = self.data_source.is_asset_supported(asset).await?;
        self.support_cache.insert(asset, supported).await;
        Ok(supported)
    }
}

#[cfg(test)]
mod test {
    use metrom_data_sources::traits::fungible_assets::MockFungibleAssets;
    use mockall::predicate::eq;

    use super::*;

    #[tokio::test]
    async fn test_returns_data_source_value() {
        let asset = Address::random();
        let mut mock = MockFungibleAssets::new();
        mock.expect_is_asset_supported()
            .with(eq(asset))
            .returning(|_| Ok(true));

        let resolver = FungibleAssetsResolver::new(Arc::new(mock), Duration::from_secs(60));
        assert!(resolver.is_asset_supported(asset).await.unwrap());
    }

    #[tokio::test]
    async fn test_caches_supported_result() {
        let asset = Address::random();
        let mut mock = MockFungibleAssets::new();
        mock.expect_is_asset_supported()
            .with(eq(asset))
            .times(1)
            .returning(|_| Ok(true));

        let resolver = FungibleAssetsResolver::new(Arc::new(mock), Duration::from_secs(60));
        assert!(resolver.is_asset_supported(asset).await.unwrap());
        assert!(resolver.is_asset_supported(asset).await.unwrap());
    }

    #[tokio::test]
    async fn test_caches_unsupported_result() {
        let asset = Address::random();
        let mut mock = MockFungibleAssets::new();
        mock.expect_is_asset_supported()
            .with(eq(asset))
            .times(1)
            .returning(|_| Ok(false));

        let resolver = FungibleAssetsResolver::new(Arc::new(mock), Duration::from_secs(60));
        assert!(!resolver.is_asset_supported(asset).await.unwrap());
        assert!(!resolver.is_asset_supported(asset).await.unwrap());
    }
}
