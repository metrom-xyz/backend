use std::sync::Arc;

use diesel_async::pooled_connection::deadpool::PoolError;
use metrom_commons::BigUint;
use thiserror::Error;

use crate::{
    db::{MetromDb, ReadDbError, WriteDbError},
    subgraph::{
        FetchFactoryDeploymentBlockError, FetchNewCampaingsInBlocksRangeError, MetromSubgraphOps,
    },
};

#[derive(Error, Debug)]
pub enum IndexError {
    #[error("Could not get database connection from pool")]
    DbConnection(#[source] PoolError),
    #[error("Could not resolve from block")]
    ResolveFromBlock(#[source] ResolveFromBlockError),
    #[error("Could not get new campaigns from block {0} to {1}")]
    FetchNewCampaignsInBlocksRange(
        BigUint,
        BigUint,
        #[source] FetchNewCampaingsInBlocksRangeError,
    ),
    #[error("Could not advance indexing state in the database")]
    Advance(#[source] WriteDbError),
}

// TODO: implement specification validation and persistence

#[tracing::instrument(skip_all, fields(to_block = %to_block))]
pub async fn index<D: MetromDb, M: MetromSubgraphOps>(
    db: D,
    chain_id: BigUint,
    to_block: BigUint,
    metrom_subgraph_client: Arc<M>,
) -> Result<(), IndexError> {
    tracing::info!("Indexing new campaigns");

    let from_block = resolve_from_block(db.clone(), &chain_id, metrom_subgraph_client.clone())
        .await
        .map_err(IndexError::ResolveFromBlock)?;
    tracing::debug!("Resolved latest checkpoint block: {}", from_block);

    let mut new_campaigns = vec![];
    let mut new_pools = vec![];
    let mut new_rewards = vec![];

    let campaigns = metrom_subgraph_client
        .fetch_new_campaigns_in_blocks_range(&from_block, &to_block)
        .await
        .map_err(|err| {
            IndexError::FetchNewCampaignsInBlocksRange(from_block.clone(), to_block.clone(), err)
        })?;
    tracing::debug!(
        from_block = %from_block,
        to_block = %to_block,
        campaigns_amount = campaigns.len(),
        "Fetched new campaigns in block range",
    );

    for ((new_campaign, new_pool), new_campaign_rewards) in campaigns.into_iter() {
        new_campaigns.push(new_campaign);
        new_pools.push(new_pool);
        new_rewards.extend(new_campaign_rewards);
    }

    db.advance_indexing(
        &chain_id,
        &to_block,
        &new_campaigns,
        &new_pools,
        &new_rewards,
    )
    .await
    .map_err(IndexError::Advance)?;

    if new_campaigns.len() > 0 {
        tracing::info!("{} campaigns indexed", new_campaigns.len());
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum ResolveFromBlockError {
    #[error("Could not get chain checkpoint from the database")]
    GetCheckpoint(#[source] ReadDbError),
    #[error("Could not fetch factory deployment block")]
    FetchFactoryDeploymentBlock(#[source] FetchFactoryDeploymentBlockError),
}

pub async fn resolve_from_block<D: MetromDb, M: MetromSubgraphOps>(
    db: D,
    chain_id: &BigUint,
    metrom_subgraph_client: Arc<M>,
) -> Result<BigUint, ResolveFromBlockError> {
    let checkpoint = db
        .get_chain_checkpoint(chain_id)
        .await
        .map_err(ResolveFromBlockError::GetCheckpoint)?;

    let from_block = if let Some(checkpoint) = checkpoint.as_ref() {
        tracing::debug!("Checkpoint entity found in the database, using it");
        checkpoint.block_number.clone()
    } else {
        tracing::debug!("No checkpoint entity found in the database, fetching factory's deployment block in target chain");
        metrom_subgraph_client
            .fetch_factory_deployment_block()
            .await
            .map_err(ResolveFromBlockError::FetchFactoryDeploymentBlock)?
            .number
    };

    Ok(from_block)
}

#[cfg(test)]
mod test {
    use assert_matches::assert_matches;
    use chrono::DateTime;
    use metrom_commons::Checkpoint;
    use mockall::predicate;

    use crate::{db::MockDb, subgraph::MockMetromSubgraphClient, types::LightBlock};

    use super::*;

    #[tokio::test]
    async fn test_index_resolve_from_block_error() {
        let chain_id = "1".parse::<BigUint>().unwrap();
        let mut mocked_db = MockDb::new();
        let mocked_metrom_sugbraph_client = MockMetromSubgraphClient::new();

        let mock_chain_id = chain_id.clone();
        mocked_db.expect_clone().times(1).return_once(|| {
            let mut cloned_db = MockDb::new();

            cloned_db
                .expect_get_chain_checkpoint()
                .with(predicate::eq(mock_chain_id))
                .times(1)
                .return_once(|_| Err(ReadDbError::Fetch(diesel::result::Error::NotFound)));

            cloned_db
        });

        assert_matches!(
            index(
                mocked_db,
                chain_id,
                "1001".parse::<BigUint>().unwrap(),
                Arc::new(mocked_metrom_sugbraph_client),
            )
            .await,
            Err(IndexError::ResolveFromBlock(ResolveFromBlockError::GetCheckpoint(ReadDbError::Fetch(
                err
            )))) if err == diesel::result::Error::NotFound
        )
    }

    #[tokio::test]
    async fn test_index_fetch_new_campaigns_in_blocks_range_error() {
        let chain_id = "1".parse::<BigUint>().unwrap();
        let mut mocked_db = MockDb::new();
        let mut mocked_metrom_sugbraph_client = MockMetromSubgraphClient::new();

        let from_block = "1234".parse::<BigUint>().unwrap();
        let to_block = "12345".parse::<BigUint>().unwrap();

        let mock_chain_id = chain_id.clone();
        let mock_from_block = from_block.clone();
        mocked_db.expect_clone().times(1).return_once(move || {
            let mut cloned_db = MockDb::new();

            cloned_db
                .expect_get_chain_checkpoint()
                .with(predicate::eq(mock_chain_id.clone()))
                .times(1)
                .return_once(move |_| {
                    Ok(Some(Checkpoint {
                        chain_id: mock_chain_id.clone(),
                        block_number: mock_from_block,
                    }))
                });

            cloned_db
        });

        mocked_metrom_sugbraph_client
            .expect_fetch_new_campaigns_in_blocks_range()
            .times(1)
            .return_once(|_, _| Err(FetchNewCampaingsInBlocksRangeError::NoData));

        assert_matches!(
            index(
                mocked_db,
                chain_id,
                to_block.clone(),
                Arc::new(mocked_metrom_sugbraph_client),
            )
            .await,
            Err(IndexError::FetchNewCampaignsInBlocksRange(err_from_block, err_to_block, err))
            if err_from_block == from_block && err_to_block == to_block && match err {
                FetchNewCampaingsInBlocksRangeError::NoData => true,
                _ => false
            }
        )
    }

    #[tokio::test]
    async fn test_resolve_from_block_db_error() {
        let chain_id = "1".parse::<BigUint>().unwrap();
        let mut mocked_db = MockDb::new();
        let mocked_metrom_sugbraph_client = MockMetromSubgraphClient::new();

        mocked_db
            .expect_get_chain_checkpoint()
            .with(predicate::eq(chain_id.clone()))
            .times(1)
            .return_once(|_| Err(ReadDbError::Fetch(diesel::result::Error::NotFound)));

        assert_matches!(
            resolve_from_block(
                mocked_db,
                &chain_id,
                Arc::new(mocked_metrom_sugbraph_client),
            )
            .await,
            Err(ResolveFromBlockError::GetCheckpoint(ReadDbError::Fetch(
                err
            ))) if err == diesel::result::Error::NotFound
        )
    }

    #[tokio::test]
    async fn test_resolve_from_block_no_checkpoint() {
        let chain_id = "1".parse::<BigUint>().unwrap();
        let mut mocked_db = MockDb::new();
        let mut mocked_metrom_sugbraph_client = MockMetromSubgraphClient::new();

        let expected_from_block = "1234".parse::<BigUint>().unwrap();

        mocked_db
            .expect_get_chain_checkpoint()
            .with(predicate::eq(chain_id.clone()))
            .times(1)
            .returning(|_| Ok(None));

        let returned_from_block = LightBlock {
            number: expected_from_block.clone(),
            timestamp: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
        };
        mocked_metrom_sugbraph_client
            .expect_fetch_factory_deployment_block()
            .times(1)
            .return_once(|| Ok(returned_from_block));

        assert_eq!(
            resolve_from_block(
                mocked_db,
                &chain_id,
                Arc::new(mocked_metrom_sugbraph_client)
            )
            .await
            .unwrap(),
            expected_from_block,
        )
    }

    #[tokio::test]
    async fn test_resolve_from_block_with_checkpoint() {
        let chain_id = "1".parse::<BigUint>().unwrap();
        let mut mocked_db = MockDb::new();
        let mocked_metrom_sugbraph_client = MockMetromSubgraphClient::new();

        let expected_from_block = "1234".parse::<BigUint>().unwrap();

        let checkpoint = Checkpoint {
            chain_id: chain_id.clone(),
            block_number: expected_from_block.clone(),
        };
        mocked_db
            .expect_get_chain_checkpoint()
            .with(predicate::eq(chain_id.clone()))
            .times(1)
            .return_once(|_| Ok(Some(checkpoint)));

        assert_eq!(
            resolve_from_block(
                mocked_db,
                &chain_id,
                Arc::new(mocked_metrom_sugbraph_client)
            )
            .await
            .unwrap(),
            expected_from_block,
        )
    }
}
