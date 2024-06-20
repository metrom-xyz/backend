mod validate;

use std::{collections::HashMap, sync::Arc};

use metrom_commons::types::BigUint;
use thiserror::Error;
use tokio::task::JoinSet;
use tracing_futures::Instrument;

use crate::{
    data_manager::DataManager,
    db::{MetromDb, ReadDbError, WriteDbError},
    s3::S3,
    subgraph::{
        AmmSubgraph, FetchMetromDeploymentBlockError, FetchNewCampaignsInRangeError, MetromSubgraph,
    },
};

#[derive(Error, Debug)]
pub enum IndexError {
    #[error("Could not resolve from block")]
    ResolveFromBlock(#[source] ResolveFromBlockError),
    #[error("Could not get new campaigns from block {0} to {1}")]
    FetchNewCampaignsInBlocksRange(BigUint, BigUint, #[source] FetchNewCampaignsInRangeError),
    #[error("Could not advance indexing state in the database")]
    Advance(#[source] WriteDbError),
}

#[tracing::instrument(skip_all)]
pub async fn index<DB: MetromDb, DM: DataManager, S: S3, AS: AmmSubgraph, MS: MetromSubgraph>(
    db: DB,
    s3: Arc<S>,
    data_manager_client: Arc<DM>,
    amm_subgraph_clients: Arc<HashMap<String, Arc<AS>>>,
    to_block: BigUint,
    metrom_subgraph_client: Arc<MS>,
) -> Result<(), IndexError> {
    tracing::info!("Indexing new campaigns");

    let from_block = resolve_from_block(db.clone(), metrom_subgraph_client.clone())
        .await
        .map_err(IndexError::ResolveFromBlock)?;
    tracing::debug!("Resolved last checkpoint block: {}", from_block);

    let indexed_campaigns = metrom_subgraph_client
        .fetch_new_campaigns_in_blocks_range(&from_block, &to_block)
        .await
        .map_err(|err| {
            IndexError::FetchNewCampaignsInBlocksRange(from_block.clone(), to_block.clone(), err)
        })?;

    let mut join_set = JoinSet::new();
    for indexed_campaign in indexed_campaigns.into_iter() {
        join_set.spawn(
            validate::validate(
                s3.clone(),
                data_manager_client.clone(),
                amm_subgraph_clients.clone(),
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
        .map_err(IndexError::Advance)?;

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

pub async fn resolve_from_block<DB: MetromDb, MS: MetromSubgraph>(
    db: DB,
    metrom_subgraph_client: Arc<MS>,
) -> Result<BigUint, ResolveFromBlockError> {
    let checkpoint = db
        .get_checkpoint()
        .await
        .map_err(ResolveFromBlockError::GetCheckpoint)?;

    let from_block = if let Some(checkpoint) = checkpoint.as_ref() {
        tracing::debug!("Checkpoint entity found in the database, using it");
        checkpoint.block_number.clone()
    } else {
        tracing::debug!("No checkpoint entity found in the database, fetching Metrom's deployment block in target chain");
        metrom_subgraph_client
            .fetch_metrom_deployment_block()
            .await
            .map_err(ResolveFromBlockError::FetchMetromDeploymentBlock)?
            .number
    };

    Ok(from_block)
}

// #[cfg(test)]
// mod test {
//     use assert_matches::assert_matches;
//     use chrono::DateTime;
//     use metrom_commons::{
//         clients::subgraph::SubgraphQueryError,
//         types::{Checkpoint, CHECKPOINT_ID},
//     };

//     use crate::{
//         data_manager::MockDataManager,
//         db::MockDb,
//         s3::MockS3,
//         subgraph::{MockAmmSubgraph, MockMetromSubgraph},
//         types::LightBlock,
//     };

//     use super::*;

//     #[tokio::test]
//     async fn test_index_resolve_from_block_error() {
//         let mut mocked_db = MockDb::new();
//         let mocked_s3 = MockS3::new();
//         let mocked_metrom_sugbraph_client = MockMetromSubgraph::new();
//         let mocked_amm_sugbraph_client = MockAmmSubgraph::new();
//         let mocked_data_manager = MockDataManager::new();

//         mocked_db.expect_clone().times(1).return_once(|| {
//             let mut cloned_db = MockDb::new();

//             cloned_db
//                 .expect_get_checkpoint()
//                 .times(1)
//                 .return_once(|| Err(ReadDbError::Fetch(diesel::result::Error::NotFound)));

//             cloned_db
//         });

//         let mut amm_subgraph_clients = HashMap::new();
//         amm_subgraph_clients.insert("foo".to_owned(), Arc::new(mocked_amm_sugbraph_client));

//         assert_matches!(
//             index(
//                 mocked_db,
//                 Arc::new(mocked_s3),
//                 Arc::new(mocked_data_manager),
//                 Arc::new(amm_subgraph_clients),
//                 "1001".parse::<BigUint>().unwrap(),
//                 Arc::new(mocked_metrom_sugbraph_client),
//             )
//             .await,
//             Err(IndexError::ResolveFromBlock(ResolveFromBlockError::GetCheckpoint(ReadDbError::Fetch(
//                 err
//             )))) if err == diesel::result::Error::NotFound
//         )
//     }

//     #[tokio::test]
//     async fn test_index_fetch_new_campaigns_in_blocks_range_error() {
//         let mut mocked_db = MockDb::new();
//         let mocked_s3 = MockS3::new();
//         let mut mocked_metrom_sugbraph_client = MockMetromSubgraph::new();
//         let mocked_amm_sugbraph_client = MockAmmSubgraph::new();
//         let mocked_data_manager = MockDataManager::new();

//         let from_block = "1234".parse::<BigUint>().unwrap();
//         let to_block = "12345".parse::<BigUint>().unwrap();

//         let mock_from_block = from_block.clone();
//         mocked_db.expect_clone().times(1).return_once(move || {
//             let mut cloned_db = MockDb::new();

//             cloned_db
//                 .expect_get_checkpoint()
//                 .times(1)
//                 .return_once(move || {
//                     Ok(Some(Checkpoint {
//                         id: CHECKPOINT_ID,
//                         block_number: mock_from_block,
//                     }))
//                 });

//             cloned_db
//         });

//         mocked_metrom_sugbraph_client
//             .expect_fetch_new_campaigns_in_blocks_range()
//             .times(1)
//             .return_once(|_, _| {
//                 Box::pin(async {
//                     Err(FetchNewCampaignsInRangeError::Query(
//                         SubgraphQueryError::NoData,
//                     ))
//                 })
//             });

//         let mut amm_subgraph_clients = HashMap::new();
//         amm_subgraph_clients.insert("foo".to_owned(), Arc::new(mocked_amm_sugbraph_client));

//         assert_matches!(
//             index(
//                 mocked_db,
//                 Arc::new(mocked_s3),
//                 Arc::new(mocked_data_manager),
//                 Arc::new(amm_subgraph_clients),
//                 to_block.clone(),
//                 Arc::new(mocked_metrom_sugbraph_client),
//             )
//             .await,
//             Err(IndexError::FetchNewCampaignsInBlocksRange(err_from_block, err_to_block, err))
//             if err_from_block == from_block && err_to_block == to_block && match err {
//                 FetchNewCampaignsInRangeError::Query(SubgraphQueryError::NoData) => true,
//                 _ => false
//             }
//         )
//     }

//     #[tokio::test]
//     async fn test_resolve_from_block_db_error() {
//         let mut mocked_db = MockDb::new();
//         let mocked_metrom_sugbraph_client = MockMetromSubgraph::new();

//         mocked_db
//             .expect_get_checkpoint()
//             .times(1)
//             .return_once(|| Err(ReadDbError::Fetch(diesel::result::Error::NotFound)));

//         assert_matches!(
//             resolve_from_block(
//                 mocked_db,
//                 Arc::new(mocked_metrom_sugbraph_client),
//             )
//             .await,
//             Err(ResolveFromBlockError::GetCheckpoint(ReadDbError::Fetch(
//                 err
//             ))) if err == diesel::result::Error::NotFound
//         )
//     }

//     #[tokio::test]
//     async fn test_resolve_from_block_no_checkpoint() {
//         let mut mocked_db = MockDb::new();
//         let mut mocked_metrom_sugbraph_client = MockMetromSubgraph::new();

//         let expected_from_block = "1234".parse::<BigUint>().unwrap();

//         mocked_db
//             .expect_get_checkpoint()
//             .times(1)
//             .returning(|| Ok(None));

//         let returned_from_block = LightBlock {
//             number: expected_from_block.clone(),
//             timestamp: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
//         };
//         mocked_metrom_sugbraph_client
//             .expect_fetch_metrom_deployment_block()
//             .times(1)
//             .return_once(|| Box::pin(async { Ok(returned_from_block) }));

//         assert_eq!(
//             resolve_from_block(mocked_db, Arc::new(mocked_metrom_sugbraph_client))
//                 .await
//                 .unwrap(),
//             expected_from_block,
//         )
//     }

//     #[tokio::test]
//     async fn test_resolve_from_block_with_checkpoint() {
//         let mut mocked_db = MockDb::new();
//         let mocked_metrom_sugbraph_client = MockMetromSubgraph::new();

//         let expected_from_block = "1234".parse::<BigUint>().unwrap();

//         let checkpoint = Checkpoint {
//             id: CHECKPOINT_ID,
//             block_number: expected_from_block.clone(),
//         };
//         mocked_db
//             .expect_get_checkpoint()
//             .times(1)
//             .return_once(|| Ok(Some(checkpoint)));

//         assert_eq!(
//             resolve_from_block(mocked_db, Arc::new(mocked_metrom_sugbraph_client))
//                 .await
//                 .unwrap(),
//             expected_from_block,
//         )
//     }
// }
