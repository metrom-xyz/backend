mod validate;

use anyhow::Context;
use metrom_commons::types::chain_type::ChainType;
use metrom_resolver_client::ResolverClient;
use std::sync::Arc;
use tokio::task::JoinSet;
use tracing::Instrument;

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db, s3::S3Client};

#[cfg_attr(test, mockall_double::double)]
use metrom_commons::subgraphs::metrom::MetromSubgraphClient;

#[allow(clippy::too_many_arguments)]
pub async fn index_campaigns(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    to_block: i64,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
    resolver_client: Arc<ResolverClient>,
) -> anyhow::Result<()> {
    tracing::info!("Indexing new campaigns");

    let from_block = resolve_from_block(
        chain_type,
        chain_id,
        db.clone(),
        metrom_subgraph_client.clone(),
    )
    .in_current_span()
    .await
    .context("Could not resolve from block for indexing operation")?;

    let indexed_campaigns = metrom_subgraph_client
        .fetch_new_campaigns_in_blocks_range(from_block, to_block)
        .in_current_span()
        .await
        .with_context(|| {
            format!("Could not fetch new campaigns in block range {from_block} to {to_block}")
        })?;

    let mut join_set = JoinSet::new();
    for indexed_campaign in indexed_campaigns.into_iter() {
        match chain_type {
            ChainType::Evm => {
                join_set.spawn(
                    validate::evm::validate(
                        chain_type,
                        chain_id,
                        resolver_client.clone(),
                        s3.clone(),
                        data_manager_client.clone(),
                        indexed_campaign,
                    )
                    .in_current_span(),
                );
            }
            ChainType::Aptos => {
                join_set.spawn(
                    validate::aptos::validate(
                        chain_id,
                        resolver_client.clone(),
                        s3.clone(),
                        data_manager_client.clone(),
                        indexed_campaign,
                    )
                    .in_current_span(),
                );
            }
        }
    }

    let mut indexed_campaigns = vec![];
    while let Some(join_result) = join_set.join_next().in_current_span().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    "An error occurred while joining a campaign indexing task, address immediately: {err:?}"
                );
            }
            Ok(indexed_campaign) => indexed_campaigns.push(indexed_campaign),
        };
    }

    let (valid, invalid) = db
        .advance_indexing(chain_type, chain_id, to_block, indexed_campaigns)
        .in_current_span()
        .await
        .context("Could not advance indexing in the database")?;

    if valid + invalid == 0 {
        tracing::info!(
            "No new campaigns indexed in range {} to {}",
            from_block,
            to_block
        );
    } else {
        tracing::info!(
            "{} new campaigns indexed in range {} to {} ({} valid, {} invalid)",
            valid + invalid,
            from_block,
            to_block,
            valid,
            invalid
        );
    }

    Ok(())
}

pub async fn resolve_from_block(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
) -> anyhow::Result<i64> {
    let checkpoint_block_number = db
        .get_checkpoint_block_number(chain_type, chain_id)
        .in_current_span()
        .await
        .context("Could not get checkpoint block number from the database")?;

    let from_block = if let Some(checkpoint_block_number) = checkpoint_block_number {
        checkpoint_block_number
    } else {
        metrom_subgraph_client
            .fetch_metrom_deployment_block()
            .in_current_span()
            .await
            .context("Could not fetch Metrom deployment block from the subgraph")?
            .number
    };

    Ok(from_block)
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use chrono::DateTime;
    use metrom_commons::types::BlockNumberAndTimestamp;

    use super::*;

    #[tokio::test]
    async fn test_index_resolve_from_block_error() {
        let mut mocked_db = Db::default();
        let mocked_resolver = ResolverClient::new("mocked".into(), Duration::from_secs(0)).unwrap();
        let mocked_s3 = S3Client::default();
        let mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
        let mocked_data_manager = DataManagerClient::default();

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(|_, _| Err(anyhow::anyhow!("Foo")));

        assert!(
            index_campaigns(
                ChainType::Evm,
                1i32,
                Arc::new(mocked_db),
                Arc::new(mocked_s3),
                Arc::new(mocked_data_manager),
                0,
                Arc::new(mocked_metrom_sugbraph_client),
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
        let mut mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
        let mocked_data_manager = DataManagerClient::default();
        let chain_id = 1i32;

        let from_block = 1234;
        let to_block = 12345;

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(move |_, _| Ok(Some(from_block)));

        mocked_metrom_sugbraph_client
            .expect_fetch_new_campaigns_in_blocks_range()
            .times(1)
            .return_once(|_, _| Err(anyhow::anyhow!("Foo")));

        assert!(
            index_campaigns(
                ChainType::Evm,
                chain_id,
                Arc::new(mocked_db),
                Arc::new(mocked_s3),
                Arc::new(mocked_data_manager),
                to_block,
                Arc::new(mocked_metrom_sugbraph_client),
                Arc::new(mocked_resolver),
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn test_resolve_from_block_db_error() {
        let mut mocked_db = Db::default();
        let mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
        let chain_type = ChainType::Evm;
        let chain_id = 1i32;

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(|_, _| Err(anyhow::anyhow!("Foo")));

        assert!(
            resolve_from_block(
                chain_type,
                chain_id,
                Arc::new(mocked_db),
                Arc::new(mocked_metrom_sugbraph_client)
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn test_resolve_from_block_no_checkpoint() {
        let mut mocked_db = Db::default();
        let mut mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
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
        mocked_metrom_sugbraph_client
            .expect_fetch_metrom_deployment_block()
            .times(1)
            .return_once(|| Ok(returned_from_block));

        assert_eq!(
            resolve_from_block(
                chain_type,
                chain_id,
                Arc::new(mocked_db),
                Arc::new(mocked_metrom_sugbraph_client)
            )
            .await
            .unwrap(),
            expected_from_block,
        )
    }

    #[tokio::test]
    async fn test_resolve_from_block_with_checkpoint() {
        let mut mocked_db = Db::default();
        let mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
        let chain_type = ChainType::Evm;
        let chain_id = 1i32;

        let expected_from_block = 1234;

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(move |_, _| Ok(Some(expected_from_block)));

        assert_eq!(
            resolve_from_block(
                chain_type,
                chain_id,
                Arc::new(mocked_db),
                Arc::new(mocked_metrom_sugbraph_client)
            )
            .await
            .unwrap(),
            expected_from_block,
        )
    }
}
