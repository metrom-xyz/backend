mod validate;

use anyhow::Context;
use metrom_commons::types::{
    BlockNumberAndTimestamp, address::Address, campaign_target::CampaignTarget,
    chain_type::ChainType,
};
use metrom_data_sources::{registry::DataSourcesRegistry, traits::metrom::MetromDataSource};
use metrom_resolver_client::ResolverClient;
use std::sync::Arc;
use tokio::task::JoinSet;
use tracing::Instrument;

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db, s3::S3Client};

#[allow(clippy::too_many_arguments)]
pub async fn index_campaigns(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    s3: Arc<S3Client>,
    data_manager: Arc<DataManagerClient>,
    to_block: BlockNumberAndTimestamp,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver: Arc<ResolverClient>,
) -> anyhow::Result<()> {
    tracing::info!("Indexing new campaigns");

    let metrom_data_source = data_sources_registry
        .try_get_metrom(chain_type, chain_id)
        .with_context(|| {
            format!("No Metrom data source for chain with type {chain_type} and id {chain_id}")
        })?;
    if !metrom_data_source
        .ready(to_block.timestamp)
        .await
        .context("Could not determine ready state for Metrom data source")?
    {
        anyhow::bail!("Metrom data source is not ready",);
    }

    let from_block_number =
        resolve_from_block_number(chain_type, chain_id, db.clone(), metrom_data_source)
            .await
            .context("Could not resolve from block for indexing operation")?;

    let indexed_campaigns = metrom_data_source
        .fetch_new_campaigns_in_blocks_range(from_block_number, to_block.number)
        .await
        .with_context(|| {
            format!(
                "Could not fetch new campaigns in block range {} to {}",
                from_block_number, to_block.number
            )
        })?;

    let mut join_set = JoinSet::new();
    for indexed_campaign in indexed_campaigns.into_iter() {
        join_set.spawn(
            validate::validate(
                chain_type,
                chain_id,
                data_sources_registry.clone(),
                resolver.clone(),
                s3.clone(),
                data_manager.clone(),
                indexed_campaign,
            )
            .in_current_span(),
        );
    }

    let mut indexed_campaigns = vec![];
    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    "An error occurred while joining a campaign indexing task, address immediately: {err:?}"
                );
            }
            Ok(indexed_campaign) => indexed_campaigns.push(indexed_campaign),
        };
    }

    let registrations: Vec<(Address, alloy::primitives::B256, chrono::NaiveDateTime, chrono::NaiveDateTime)> =
        indexed_campaigns
            .iter()
            .filter(|b| b.campaign.valid)
            .filter_map(|b| {
                let asset = match b.target.as_ref()? {
                    CampaignTarget::HoldFungibleAsset(t) => t.asset,
                    CampaignTarget::Erc4626Vault(t) => t.vault,
                    _ => return None,
                };
                Some((asset, b.campaign.id, b.campaign.from, b.campaign.to))
            })
            .collect();

    let (valid, invalid) = db
        .advance_indexing(chain_type, chain_id, to_block.number, indexed_campaigns)
        .await
        .context("Could not advance indexing in the database")?;

    if let Ok(fungible_assets) = data_sources_registry.try_get_fungible_asset(chain_type, chain_id) {
        for (asset, campaign_id, from, to) in registrations {
            if let Err(err) = fungible_assets
                .register_indexing_task(asset, campaign_id, from, to)
                .await
            {
                tracing::error!(
                    %asset,
                    %campaign_id,
                    ?err,
                    "Could not register fungible asset indexing task; manual recovery may be required"
                );
            }
        }
    }

    if valid + invalid == 0 {
        tracing::info!(
            "No new campaigns indexed in range {} to {}",
            from_block_number,
            to_block.number
        );
    } else {
        tracing::info!(
            "{} new campaigns indexed in range {} to {} ({} valid, {} invalid)",
            valid + invalid,
            from_block_number,
            to_block.number,
            valid,
            invalid
        );
    }

    Ok(())
}

pub async fn resolve_from_block_number(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    metrom_data_source: &dyn MetromDataSource,
) -> anyhow::Result<i64> {
    let checkpoint_block_number = db
        .get_checkpoint_block_number(chain_type, chain_id)
        .await
        .context("Could not get checkpoint block number from the database")?;

    let from_block = if let Some(checkpoint_block_number) = checkpoint_block_number {
        checkpoint_block_number
    } else {
        metrom_data_source
            .fetch_metrom_deployment_block()
            .await
            .context("Could not fetch Metrom deployment block from the data source")?
            .number
    };

    Ok(from_block)
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use chrono::{DateTime, Utc};
    use metrom_commons::types::BlockNumberAndTimestamp;
    use metrom_data_sources::traits::metrom::MockMetrom;

    use super::*;

    #[tokio::test]
    async fn test_index_resolve_from_block_error() {
        let mut mocked_db = Db::default();
        let chain_id = 1i32;
        let mocked_resolver = ResolverClient::new("mocked".into(), Duration::from_secs(0)).unwrap();
        let mocked_s3 = S3Client::default();
        let mocked_data_manager = DataManagerClient::default();

        let mut mocked_metrom_data_source = MockMetrom::default();
        mocked_metrom_data_source
            .expect_ready()
            .times(1)
            .return_once(|_| Ok(true));

        let mut data_sources_registry = DataSourcesRegistry::builder().build();
        data_sources_registry
            .metrom
            .entry(ChainType::Evm)
            .or_default()
            .insert(chain_id, Some(Box::new(mocked_metrom_data_source)));

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(|_, _| Err(anyhow::anyhow!("Foo")));

        assert!(
            index_campaigns(
                ChainType::Evm,
                chain_id,
                Arc::new(mocked_db),
                Arc::new(mocked_s3),
                Arc::new(mocked_data_manager),
                BlockNumberAndTimestamp {
                    number: 0,
                    timestamp: Utc::now().naive_utc()
                },
                Arc::new(data_sources_registry),
                Arc::new(mocked_resolver),
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn test_index_fetch_new_campaigns_in_blocks_range_error() {
        let mut mocked_db = Db::default();
        let mocked_resolver = ResolverClient::new("mocked".into(), Duration::from_secs(0)).unwrap();
        let mocked_s3 = S3Client::default();
        let mocked_data_manager = DataManagerClient::default();
        let chain_id = 1i32;

        let from_block = 1234;
        let to_block = BlockNumberAndTimestamp {
            number: 12345,
            timestamp: Utc::now().naive_utc(),
        };

        let mut mocked_metrom_data_source = MockMetrom::default();
        mocked_metrom_data_source
            .expect_ready()
            .times(1)
            .return_once(|_| Ok(true));

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(move |_, _| Ok(Some(from_block)));

        mocked_metrom_data_source
            .expect_fetch_new_campaigns_in_blocks_range()
            .times(1)
            .return_once(|_, _| Err(anyhow::anyhow!("Foo")));

        let mut data_sources_registry = DataSourcesRegistry::builder().build();
        data_sources_registry
            .metrom
            .entry(ChainType::Evm)
            .or_default()
            .insert(chain_id, Some(Box::new(mocked_metrom_data_source)));

        assert!(
            index_campaigns(
                ChainType::Evm,
                chain_id,
                Arc::new(mocked_db),
                Arc::new(mocked_s3),
                Arc::new(mocked_data_manager),
                to_block,
                Arc::new(data_sources_registry),
                Arc::new(mocked_resolver),
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn test_resolve_from_block_db_error() {
        let mut mocked_db = Db::default();
        let mocked_metrom_data_source = MockMetrom::default();
        let chain_type = ChainType::Evm;
        let chain_id = 1i32;

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(|_, _| Err(anyhow::anyhow!("Foo")));

        assert!(
            resolve_from_block_number(
                chain_type,
                chain_id,
                Arc::new(mocked_db),
                &mocked_metrom_data_source
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn test_resolve_from_block_no_checkpoint() {
        let mut mocked_db = Db::default();
        let mut mocked_metrom_data_source = MockMetrom::default();
        let chain_type = ChainType::Evm;
        let chain_id = 1i32;

        let expected_from_block = 1234;

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .returning(|_, _| Ok(None));

        let returned_from_block = BlockNumberAndTimestamp {
            number: expected_from_block,
            timestamp: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
        };
        mocked_metrom_data_source
            .expect_fetch_metrom_deployment_block()
            .times(1)
            .return_once(move || Ok(returned_from_block));

        assert_eq!(
            resolve_from_block_number(
                chain_type,
                chain_id,
                Arc::new(mocked_db),
                &mocked_metrom_data_source
            )
            .await
            .unwrap(),
            expected_from_block,
        )
    }

    #[tokio::test]
    async fn test_resolve_from_block_with_checkpoint() {
        let mut mocked_db = Db::default();
        let mocked_metrom_data_source = MockMetrom::default();
        let chain_type = ChainType::Evm;
        let chain_id = 1i32;

        let expected_from_block = 1234;

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(move |_, _| Ok(Some(expected_from_block)));

        assert_eq!(
            resolve_from_block_number(
                chain_type,
                chain_id,
                Arc::new(mocked_db),
                &mocked_metrom_data_source
            )
            .await
            .unwrap(),
            expected_from_block,
        )
    }
}
