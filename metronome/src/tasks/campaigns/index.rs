mod validate;

use metrom_resolver_client::ResolverClient;
use std::sync::Arc;
use thiserror::Error;
use tokio::task::JoinSet;

use crate::{
    db::{indexing::AdvanceIndexingError, ReadDbError},
    liquity_v2s_registry::LiquityV2sRegistry,
    subgraph::{FetchMetromDeploymentBlockError, FetchNewCampaignsInRangeError},
};

#[cfg_attr(test, mockall_double::double)]
use crate::{
    data_manager::DataManagerClient, db::Db, s3::S3Client, subgraph::MetromSubgraphClient,
};

#[derive(Error, Debug)]
pub enum IndexCampaignsError {
    #[error("Could not resolve from block")]
    ResolveFromBlock(#[source] ResolveFromBlockError),
    #[error("Could not get new campaigns from block {0} to {1}")]
    FetchNewCampaignsInBlocksRange(i64, i64, #[source] FetchNewCampaignsInRangeError),
    #[error("Could not advance indexing state in the database")]
    Advance(#[source] AdvanceIndexingError),
}

#[tracing::instrument(skip_all)]
#[allow(clippy::too_many_arguments)]
pub async fn index_campaigns(
    chain_id: i32,
    db: Arc<Db>,
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    liquity_v2s_registry: Arc<LiquityV2sRegistry>,
    to_block: i64,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
    resolver: Arc<ResolverClient>,
) -> Result<(), IndexCampaignsError> {
    tracing::info!("Indexing new campaigns");

    let from_block = resolve_from_block(chain_id, db.clone(), metrom_subgraph_client.clone())
        .await
        .map_err(IndexCampaignsError::ResolveFromBlock)?;

    let indexed_campaigns = metrom_subgraph_client
        .fetch_new_campaigns_in_blocks_range(from_block, to_block)
        .await
        .map_err(|err| {
            IndexCampaignsError::FetchNewCampaignsInBlocksRange(from_block, to_block, err)
        })?;

    let mut join_set = JoinSet::new();
    for indexed_campaign in indexed_campaigns.into_iter() {
        join_set.spawn(validate::validate(
            chain_id,
            resolver.clone(),
            s3.clone(),
            data_manager_client.clone(),
            liquity_v2s_registry.clone(),
            indexed_campaign,
        ));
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

    let (valid, invalid) = db
        .advance_indexing(chain_id, to_block, indexed_campaigns)
        .await
        .map_err(IndexCampaignsError::Advance)?;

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

#[derive(Error, Debug)]
pub enum ResolveFromBlockError {
    #[error("Could not get chain checkpoint from the database")]
    GetCheckpoint(#[source] ReadDbError),
    #[error("Could not fetch factory deployment block")]
    FetchMetromDeploymentBlock(#[source] FetchMetromDeploymentBlockError),
}

pub async fn resolve_from_block(
    chain_id: i32,
    db: Arc<Db>,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
) -> Result<i64, ResolveFromBlockError> {
    let checkpoint_block_number = db
        .get_checkpoint_block_number(chain_id)
        .await
        .map_err(ResolveFromBlockError::GetCheckpoint)?;

    let from_block = if let Some(checkpoint_block_number) = checkpoint_block_number {
        checkpoint_block_number
    } else {
        metrom_subgraph_client
            .fetch_metrom_deployment_block()
            .await
            .map_err(ResolveFromBlockError::FetchMetromDeploymentBlock)?
            .number
    };

    Ok(from_block)
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use chrono::DateTime;
    use metrom_commons::{clients::subgraph::SubgraphQueryError, types::LightBlock};

    use super::*;

    #[tokio::test]
    async fn test_index_resolve_from_block_error() {
        let mut mocked_db = Db::default();
        let mocked_resolver = ResolverClient::new("mocked".into(), Duration::from_secs(0)).unwrap();
        let mocked_s3 = S3Client::default();
        let mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
        let mocked_data_manager = DataManagerClient::default();
        let mocked_liquity_v2s_registry = LiquityV2sRegistry::default();

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(|_| Err(ReadDbError::Connect(deadpool_postgres::PoolError::Closed)));

        assert!(index_campaigns(
            1i32,
            Arc::new(mocked_db),
            Arc::new(mocked_s3),
            Arc::new(mocked_data_manager),
            Arc::new(mocked_liquity_v2s_registry),
            0,
            Arc::new(mocked_metrom_sugbraph_client),
            Arc::new(mocked_resolver),
        )
        .await
        .is_err_and(|err| matches!(
            err,
            IndexCampaignsError::ResolveFromBlock(ResolveFromBlockError::GetCheckpoint(
                ReadDbError::Connect(_)
            ))
        )));
    }

    #[tokio::test]
    async fn test_index_fetch_new_campaigns_in_blocks_range_error() {
        let mut mocked_db = Db::default();
        let mocked_resolver = ResolverClient::new("mocked".into(), Duration::from_secs(0)).unwrap();
        let mocked_s3 = S3Client::default();
        let mut mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
        let mocked_data_manager = DataManagerClient::default();
        let mocked_liquity_v2s_registry = LiquityV2sRegistry::default();
        let chain_id = 1i32;

        let from_block = 1234;
        let to_block = 12345;

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(move |_| Ok(Some(from_block)));

        mocked_metrom_sugbraph_client
            .expect_fetch_new_campaigns_in_blocks_range()
            .times(1)
            .return_once(|_, _| {
                Err(FetchNewCampaignsInRangeError::Query(
                    SubgraphQueryError::NoData,
                ))
            });

        assert!(index_campaigns(
            chain_id,
            Arc::new(mocked_db),
            Arc::new(mocked_s3),
            Arc::new(mocked_data_manager),
            Arc::new(mocked_liquity_v2s_registry),
            to_block,
            Arc::new(mocked_metrom_sugbraph_client),
            Arc::new(mocked_resolver),
        )
        .await
        .is_err_and(|err| matches!(
            err,
            IndexCampaignsError::FetchNewCampaignsInBlocksRange(err_from_block, err_to_block, err)
                if err_from_block == from_block &&
                    err_to_block == to_block &&
                    matches!(err, FetchNewCampaignsInRangeError::Query(SubgraphQueryError::NoData))
        )));
    }

    #[tokio::test]
    async fn test_resolve_from_block_db_error() {
        let mut mocked_db = Db::default();
        let mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
        let chain_id = 1i32;

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(|_| Err(ReadDbError::Connect(deadpool_postgres::PoolError::Closed)));

        assert!(resolve_from_block(
            chain_id,
            Arc::new(mocked_db),
            Arc::new(mocked_metrom_sugbraph_client)
        )
        .await
        .is_err_and(|err| matches!(
            err,
            ResolveFromBlockError::GetCheckpoint(ReadDbError::Connect(_))
        )));
    }

    #[tokio::test]
    async fn test_resolve_from_block_no_checkpoint() {
        let mut mocked_db = Db::default();
        let mut mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
        let chain_id = 1i32;

        let expected_from_block = 1234;

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .returning(|_| Ok(None));

        let returned_from_block = LightBlock {
            number: expected_from_block,
            timestamp: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
        };
        mocked_metrom_sugbraph_client
            .expect_fetch_metrom_deployment_block()
            .times(1)
            .return_once(|| Ok(returned_from_block));

        assert_eq!(
            resolve_from_block(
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
        let chain_id = 1i32;

        let expected_from_block = 1234;

        mocked_db
            .expect_get_checkpoint_block_number()
            .times(1)
            .return_once(move |_| Ok(Some(expected_from_block)));

        assert_eq!(
            resolve_from_block(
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
