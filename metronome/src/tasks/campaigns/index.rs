mod validate;

use std::{collections::HashMap, sync::Arc};

use metrom_commons::types::BigUint;
use thiserror::Error;
use tokio::task::JoinSet;

use crate::{
    db::{ReadDbError, WriteDbError},
    subgraph::{FetchMetromDeploymentBlockError, FetchNewCampaignsInRangeError},
};

#[cfg_attr(test, mockall_double::double)]
use crate::{
    data_manager::DataManagerClient,
    db::Db,
    s3::S3Client,
    subgraph::{AmmSubgraphClient, MetromSubgraphClient},
};

#[derive(Error, Debug)]
pub enum IndexCampaignsError {
    #[error("Could not resolve from block")]
    ResolveFromBlock(#[source] ResolveFromBlockError),
    #[error("Could not get new campaigns from block {0} to {1}")]
    FetchNewCampaignsInBlocksRange(BigUint, BigUint, #[source] FetchNewCampaignsInRangeError),
    #[error("Could not advance indexing state in the database")]
    Advance(#[source] WriteDbError),
}

#[tracing::instrument(skip_all)]
pub async fn index_campaigns(
    db: Db,
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    amm_subgraph_clients: Arc<HashMap<String, Arc<AmmSubgraphClient>>>,
    to_block: BigUint,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
) -> Result<(), IndexCampaignsError> {
    tracing::info!("Indexing new campaigns");

    let from_block = resolve_from_block(db.clone(), metrom_subgraph_client.clone())
        .await
        .map_err(IndexCampaignsError::ResolveFromBlock)?;

    let indexed_campaigns = metrom_subgraph_client
        .fetch_new_campaigns_in_blocks_range(&from_block, &to_block)
        .await
        .map_err(|err| {
            IndexCampaignsError::FetchNewCampaignsInBlocksRange(
                from_block.clone(),
                to_block.clone(),
                err,
            )
        })?;

    let mut join_set = JoinSet::new();
    for indexed_campaign in indexed_campaigns.into_iter() {
        join_set.spawn(validate::validate(
            s3.clone(),
            data_manager_client.clone(),
            amm_subgraph_clients.clone(),
            indexed_campaign,
        ));
    }

    let mut indexed_campaigns = vec![];
    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    error = ?err,
                    "An error occurred while joining a campaign indexing task, address immediately"
                );
            }
            Ok(indexed_campaign) => indexed_campaigns.push(indexed_campaign),
        };
    }

    let (valid, invalid) = db
        .advance_indexing(&to_block, indexed_campaigns)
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
    db: Db,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
) -> Result<BigUint, ResolveFromBlockError> {
    let checkpoint = db
        .get_checkpoint()
        .await
        .map_err(ResolveFromBlockError::GetCheckpoint)?;

    let from_block = if let Some(checkpoint) = checkpoint.as_ref() {
        checkpoint.block_number.clone()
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
    use chrono::DateTime;
    use metrom_commons::{
        clients::subgraph::SubgraphQueryError,
        types::{Checkpoint, CHECKPOINT_ID},
    };

    use crate::types::LightBlock;

    use super::*;

    #[tokio::test]
    async fn test_index_resolve_from_block_error() {
        let mut mocked_db = Db::default();
        let mocked_s3 = S3Client::default();
        let mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
        let mocked_amm_sugbraph_client = AmmSubgraphClient::default();
        let mocked_data_manager = DataManagerClient::default();

        mocked_db.expect_clone().times(1).return_once(|| {
            let mut cloned_db = Db::default();

            cloned_db
                .expect_get_checkpoint()
                .times(1)
                .return_once(|| Err(ReadDbError::Fetch(diesel::result::Error::NotFound)));

            cloned_db
        });

        let mut amm_subgraph_clients = HashMap::new();
        amm_subgraph_clients.insert("foo".to_owned(), Arc::new(mocked_amm_sugbraph_client));

        assert!(index_campaigns(
            mocked_db,
            Arc::new(mocked_s3),
            Arc::new(mocked_data_manager),
            Arc::new(amm_subgraph_clients),
            "1001".parse::<BigUint>().unwrap(),
            Arc::new(mocked_metrom_sugbraph_client),
        )
        .await.is_err_and(|err| matches!(
            err,
            IndexCampaignsError::ResolveFromBlock(ResolveFromBlockError::GetCheckpoint(ReadDbError::Fetch(
                err
            ))) if err == diesel::result::Error::NotFound
        )));
    }

    #[tokio::test]
    async fn test_index_fetch_new_campaigns_in_blocks_range_error() {
        let mut mocked_db = Db::default();
        let mocked_s3 = S3Client::default();
        let mut mocked_metrom_sugbraph_client = MetromSubgraphClient::default();
        let mocked_amm_sugbraph_client = AmmSubgraphClient::default();
        let mocked_data_manager = DataManagerClient::default();

        let from_block = "1234".parse::<BigUint>().unwrap();
        let to_block = "12345".parse::<BigUint>().unwrap();

        let mock_from_block = from_block.clone();
        mocked_db.expect_clone().times(1).return_once(move || {
            let mut cloned_db = Db::default();

            cloned_db
                .expect_get_checkpoint()
                .times(1)
                .return_once(move || {
                    Ok(Some(Checkpoint {
                        id: CHECKPOINT_ID,
                        block_number: mock_from_block,
                    }))
                });

            cloned_db
        });

        mocked_metrom_sugbraph_client
            .expect_fetch_new_campaigns_in_blocks_range()
            .times(1)
            .return_once(|_, _| {
                Err(FetchNewCampaignsInRangeError::Query(
                    SubgraphQueryError::NoData,
                ))
            });

        let mut amm_subgraph_clients = HashMap::new();
        amm_subgraph_clients.insert("foo".to_owned(), Arc::new(mocked_amm_sugbraph_client));

        assert!(index_campaigns(
            mocked_db,
            Arc::new(mocked_s3),
            Arc::new(mocked_data_manager),
            Arc::new(amm_subgraph_clients),
            to_block.clone(),
            Arc::new(mocked_metrom_sugbraph_client),
        )
        .await
        .is_err_and(|err| matches!(
            err,
            IndexCampaignsError::FetchNewCampaignsInBlocksRange(err_from_block, err_to_block, err)
                if err_from_block == from_block && err_to_block == to_block && match err {
                    FetchNewCampaignsInRangeError::Query(SubgraphQueryError::NoData) => true,
                    _ => false
                }
        )));
    }

    #[tokio::test]
    async fn test_resolve_from_block_db_error() {
        let mut mocked_db = Db::default();
        let mocked_metrom_sugbraph_client = MetromSubgraphClient::default();

        mocked_db
            .expect_get_checkpoint()
            .times(1)
            .return_once(|| Err(ReadDbError::Fetch(diesel::result::Error::NotFound)));

        assert!(
            resolve_from_block(mocked_db, Arc::new(mocked_metrom_sugbraph_client))
                .await
                .is_err_and(|err| matches!(
                    err,
                    ResolveFromBlockError::GetCheckpoint(ReadDbError::Fetch(err)) if err == diesel::result::Error::NotFound
                ))
        );
    }

    #[tokio::test]
    async fn test_resolve_from_block_no_checkpoint() {
        let mut mocked_db = Db::default();
        let mut mocked_metrom_sugbraph_client = MetromSubgraphClient::default();

        let expected_from_block = "1234".parse::<BigUint>().unwrap();

        mocked_db
            .expect_get_checkpoint()
            .times(1)
            .returning(|| Ok(None));

        let returned_from_block = LightBlock {
            number: expected_from_block.clone(),
            timestamp: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
        };
        mocked_metrom_sugbraph_client
            .expect_fetch_metrom_deployment_block()
            .times(1)
            .return_once(|| Ok(returned_from_block));

        assert_eq!(
            resolve_from_block(mocked_db, Arc::new(mocked_metrom_sugbraph_client))
                .await
                .unwrap(),
            expected_from_block,
        )
    }

    #[tokio::test]
    async fn test_resolve_from_block_with_checkpoint() {
        let mut mocked_db = Db::default();
        let mocked_metrom_sugbraph_client = MetromSubgraphClient::default();

        let expected_from_block = "1234".parse::<BigUint>().unwrap();

        let checkpoint = Checkpoint {
            id: CHECKPOINT_ID,
            block_number: expected_from_block.clone(),
        };
        mocked_db
            .expect_get_checkpoint()
            .times(1)
            .return_once(|| Ok(Some(checkpoint)));

        assert_eq!(
            resolve_from_block(mocked_db, Arc::new(mocked_metrom_sugbraph_client))
                .await
                .unwrap(),
            expected_from_block,
        )
    }
}
