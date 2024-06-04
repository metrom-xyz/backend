use std::{num::NonZeroU32, sync::Arc};

use async_trait::async_trait;
use chrono::NaiveDateTime;
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use graphql_client::reqwest::post_graphql;
use metrom_commons::types::{
    Address, AddressFromBytesError, BigInt, BigUint, BigUintFromBigIntError, Bytes, Bytes32,
    Bytes32FromBytesError, Campaign, CampaignWithPool, Pool, Reward,
};
use thiserror::Error;

use super::{
    queries::{
        metrom_deployment_block, new_campaigns_in_blocks_range, MetromDeploymentBlock,
        NewCampaignsInBlocksRange,
    },
    SubgraphClientError,
};
use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    types::LightBlock,
};

#[derive(Error, Debug)]
pub enum FetchMetromDeploymentBlockError {
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Expected 1 Metrom to be returned, but {0} were received")]
    InconsistentMetromsAmount(usize),
    #[error("Error while converting bigint to biguint")]
    ConvertBigInt(#[source] BigUintFromBigIntError),
    #[error("Error while parsing value {0} to block time")]
    ParseTime(BigInt, #[source] chrono::ParseError),
}

#[derive(Error, Debug)]
pub enum FetchNewCampaingsInBlocksRangeError {
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("No rewards for campaign")]
    NoRewards,
    #[error("Error while converting bytes to subgraph id")]
    ConvertSubgraphId(#[source] Bytes32FromBytesError),
    #[error("Error while converting bytes to reward token address")]
    ConvertRewardToken(#[source] AddressFromBytesError),
    #[error("Error while converting bigint to biguint")]
    ConvertBigInt(#[source] BigUintFromBigIntError),
    #[error("Error while parsing string {0} to campaign from")]
    ParseFrom(String, #[source] chrono::ParseError),
    #[error("Error while parsing string {0} to campaign to")]
    ParseTo(String, #[source] chrono::ParseError),
    #[error("Error while converting bytes to campaign pool address")]
    ConvertPoolAddress(#[source] AddressFromBytesError),
}

#[async_trait]
pub trait AsyncMetromSubgraphOps {
    async fn fetch_metrom_deployment_block(
        &self,
    ) -> Result<LightBlock, FetchMetromDeploymentBlockError>;

    async fn fetch_new_campaigns_in_blocks_range(
        &self,
        from_block: &BigUint,
        to_block: &BigUint,
    ) -> Result<Vec<(CampaignWithPool, Vec<Reward>)>, FetchNewCampaingsInBlocksRangeError>;
}

pub trait MetromSubgraphOps: AsyncMetromSubgraphOps + Send + Sync + 'static {}

pub struct MetromSubgraphClient {
    pub chain_id: BigUint,
    url: reqwest::Url,
    inner: Arc<reqwest::Client>,
    rate_limiter:
        Arc<RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>>,
}

impl MetromSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(
        chain_id: BigUint,
        url: U,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            chain_id,
            inner: Arc::new(
                reqwest::Client::builder()
                    .timeout(SUBGRAPH_TIMEOUT)
                    .build()
                    .map_err(|err| SubgraphClientError::InnerClient(err))?,
            ),
            url: url
                .into_url()
                .map_err(|err| SubgraphClientError::Url(err))?,
            rate_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(SUBGRAPH_MAX_RPS).unwrap(),
            ))),
        })
    }
}

impl MetromSubgraphOps for MetromSubgraphClient {}

#[async_trait]
impl AsyncMetromSubgraphOps for MetromSubgraphClient {
    #[tracing::instrument(skip_all)]
    async fn fetch_metrom_deployment_block(
        &self,
    ) -> Result<LightBlock, FetchMetromDeploymentBlockError> {
        self.rate_limiter.until_ready().await;

        let response = post_graphql::<MetromDeploymentBlock, _>(
            &self.inner,
            self.url.clone(),
            metrom_deployment_block::Variables {},
        )
        .await
        .map_err(|err| FetchMetromDeploymentBlockError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchMetromDeploymentBlockError::Errors(errors))?;
        }

        let mut raw_metroms = response
            .data
            .ok_or(FetchMetromDeploymentBlockError::NoData)?
            .metroms;
        let raw_metroms_len = raw_metroms.len();
        if raw_metroms_len == 0 || raw_metroms_len > 1 {
            Err(FetchMetromDeploymentBlockError::InconsistentMetromsAmount(
                raw_metroms_len,
            ))?
        }

        let raw_metrom = raw_metroms.pop().unwrap();

        let number: BigUint = raw_metrom
            .transaction
            .block_number
            .try_into()
            .map_err(FetchMetromDeploymentBlockError::ConvertBigInt)?;

        let timestamp =
            NaiveDateTime::parse_from_str(&raw_metrom.transaction.timestamp.to_string(), "%s")
                .map_err(|err| {
                    FetchMetromDeploymentBlockError::ParseTime(
                        raw_metrom.transaction.timestamp.clone(),
                        err,
                    )
                })?;

        Ok(LightBlock { number, timestamp })
    }

    #[tracing::instrument(skip_all, fields(from_block = %from_block, to_block = %to_block))]
    async fn fetch_new_campaigns_in_blocks_range(
        &self,
        from_block: &BigUint,
        to_block: &BigUint,
    ) -> Result<Vec<(CampaignWithPool, Vec<Reward>)>, FetchNewCampaingsInBlocksRangeError> {
        let mut campaigns_with_rewards = vec![];
        let mut last_id = Bytes::empty();

        loop {
            self.rate_limiter.until_ready().await;

            let response = post_graphql::<NewCampaignsInBlocksRange, _>(
                &self.inner,
                self.url.clone(),
                new_campaigns_in_blocks_range::Variables {
                    from_block: from_block.clone().into(),
                    to_block: to_block.clone().into(),
                    page_size: SUBGRAPH_PAGE_SIZE,
                    last_id: last_id.clone(),
                },
            )
            .await
            .map_err(FetchNewCampaingsInBlocksRangeError::Network)?;

            if let Some(errors) = response.errors {
                Err(FetchNewCampaingsInBlocksRangeError::Errors(errors))?;
            }

            let raw_campaigns = response
                .data
                .ok_or(FetchNewCampaingsInBlocksRangeError::NoData)?
                .campaigns;

            let raw_campaigns_len = raw_campaigns.len();
            last_id = if raw_campaigns_len > 0 {
                raw_campaigns.last().unwrap().id.clone()
            } else {
                Bytes::empty()
            };

            for raw_campaign in raw_campaigns.into_iter() {
                if raw_campaign.create_event.rewards.is_empty() {
                    Err(FetchNewCampaingsInBlocksRangeError::NoRewards)?;
                }

                let campaign_id: Bytes32 = raw_campaign
                    .id
                    .try_into()
                    .map_err(FetchNewCampaingsInBlocksRangeError::ConvertSubgraphId)?;

                let target_chain_id = raw_campaign
                    .create_event
                    .chain_id
                    .try_into()
                    .map_err(FetchNewCampaingsInBlocksRangeError::ConvertBigInt)?;

                let mut rewards = vec![];
                for raw_reward in raw_campaign.create_event.rewards.into_iter() {
                    let token: Address = raw_reward
                        .token
                        .address
                        .try_into()
                        .map_err(FetchNewCampaingsInBlocksRangeError::ConvertRewardToken)?;

                    let amount: BigUint = raw_reward
                        .amount
                        .try_into()
                        .map_err(FetchNewCampaingsInBlocksRangeError::ConvertBigInt)?;

                    rewards.push(Reward {
                        chain_id: self.chain_id.clone(),
                        campaign_id: campaign_id.clone(),
                        token,
                        amount,
                    });
                }

                let raw_from = raw_campaign.create_event.from.to_string();
                let from = NaiveDateTime::parse_from_str(&raw_from, "%s")
                    .map_err(|err| FetchNewCampaingsInBlocksRangeError::ParseFrom(raw_from, err))?;

                let raw_to = raw_campaign.create_event.to.to_string();
                let to = NaiveDateTime::parse_from_str(&raw_to, "%s")
                    .map_err(|err| FetchNewCampaingsInBlocksRangeError::ParseFrom(raw_to, err))?;

                let pool_address: Address = raw_campaign
                    .create_event
                    .pool
                    .try_into()
                    .map_err(FetchNewCampaingsInBlocksRangeError::ConvertPoolAddress)?;

                let campaign_with_pool = (
                    Campaign {
                        chain_id: self.chain_id.clone(),
                        id: campaign_id.clone(),
                        from,
                        to,
                        updated_at: None,
                        snapshotted_at: None,
                    },
                    Pool {
                        campaign_chain_id: self.chain_id.clone(),
                        campaign_id,
                        address: pool_address,
                        chain_id: target_chain_id,
                        tick: None,
                        amm: None,
                    },
                );
                campaigns_with_rewards.push((campaign_with_pool, rewards));
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(campaigns_with_rewards)
    }
}

#[cfg(test)]
mockall::mock! {
    pub MetromSubgraphClient {}

    impl MetromSubgraphOps for MetromSubgraphClient {}

    #[async_trait]
    impl AsyncMetromSubgraphOps for MetromSubgraphClient {
        async fn fetch_metrom_deployment_block(
            &self,
        ) -> Result<LightBlock, FetchMetromDeploymentBlockError>;

        async fn fetch_new_campaigns_in_blocks_range(
            &self,
            from_block: &BigUint,
            to_block: &BigUint,
        ) -> Result<Vec<(CampaignWithPool, Vec<Reward>)>, FetchNewCampaingsInBlocksRangeError>;
    }
}
