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
use metrom_commons::{
    Address, BigInt, BigUint, Bytes32, Bytes32FromStrError, Campaign, Pool, Reward,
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
    types::BlockNumberAndTime,
};

#[derive(Error, Debug)]
pub enum FetchFactoryDeploymentBlockError {
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Expected 1 Metrom to be returned, but {0} were received")]
    InconsistentFactoriesAmount(usize),
    #[error("Error while parsing negative value {0} to block number")]
    NegativeNumber(BigInt),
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
    #[error("Inconsistent reward tokens and amounts for campaign")]
    InvalidRewards,
    #[error("Error while parsing string {0} to subgraph id")]
    ParseSubgraphId(String, #[source] Bytes32FromStrError),
    #[error("Error while parsing {0} to reward token")]
    ParseRewardToken(String, #[source] rustc_hex::FromHexError),
    #[error("Error while converting negative value {0} to reward amount")]
    NegativeAmount(BigInt),
    #[error("Error while parsing string {0} to campaign address")]
    ParseAddress(String, #[source] rustc_hex::FromHexError),
    #[error("Error while converting target chain id to big uint")]
    ParseTargetChainId,
    #[error("Error while parsing string {0} to campaign from")]
    ParseFrom(String, #[source] chrono::ParseError),
    #[error("Error while parsing string {0} to campaign to")]
    ParseTo(String, #[source] chrono::ParseError),
    #[error("Error while parsing string {0} to campaign pool address")]
    ParsePool(String, #[source] rustc_hex::FromHexError),
}

#[async_trait]
pub trait AsyncMetromSubgraphOps {
    async fn fetch_factory_deployment_block(
        &self,
    ) -> Result<BlockNumberAndTime, FetchFactoryDeploymentBlockError>;

    async fn fetch_new_campaigns_in_blocks_range(
        &self,
        from_block: &BigUint,
        to_block: &BigUint,
    ) -> Result<Vec<(Campaign, Pool, Vec<Reward>)>, FetchNewCampaingsInBlocksRangeError>;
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
    async fn fetch_factory_deployment_block(
        &self,
    ) -> Result<BlockNumberAndTime, FetchFactoryDeploymentBlockError> {
        self.rate_limiter.until_ready().await;

        let response = post_graphql::<MetromDeploymentBlock, _>(
            &self.inner,
            self.url.clone(),
            metrom_deployment_block::Variables {},
        )
        .await
        .map_err(|err| FetchFactoryDeploymentBlockError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchFactoryDeploymentBlockError::Errors(errors))?;
        }

        let raw_metroms = response
            .data
            .ok_or(FetchFactoryDeploymentBlockError::NoData)?
            .metroms;
        let raw_factories_len = raw_metroms.len();
        if raw_factories_len == 0 || raw_factories_len > 1 {
            Err(FetchFactoryDeploymentBlockError::InconsistentFactoriesAmount(raw_factories_len))?
        }

        let raw_metrom = raw_metroms.first().unwrap();

        let number = raw_metrom.transaction.block_number.to_biguint().ok_or(
            FetchFactoryDeploymentBlockError::NegativeNumber(
                raw_metrom.transaction.block_number.clone(),
            ),
        )?;

        let time =
            NaiveDateTime::parse_from_str(&raw_metrom.transaction.timestamp.to_string(), "%s")
                .map_err(|err| {
                    FetchFactoryDeploymentBlockError::ParseTime(
                        raw_metrom.transaction.timestamp.clone(),
                        err,
                    )
                })?;

        Ok(BlockNumberAndTime { number, time })
    }

    #[tracing::instrument(skip_all, fields(from_block = %from_block, to_block = %to_block))]
    async fn fetch_new_campaigns_in_blocks_range(
        &self,
        from_block: &BigUint,
        to_block: &BigUint,
    ) -> Result<Vec<(Campaign, Pool, Vec<Reward>)>, FetchNewCampaingsInBlocksRangeError> {
        let mut campaigns_with_rewards = vec![];
        let mut last_id = "".to_owned();

        loop {
            self.rate_limiter.until_ready().await;

            let response = post_graphql::<NewCampaignsInBlocksRange, _>(
                &self.inner,
                self.url.clone(),
                new_campaigns_in_blocks_range::Variables {
                    from_block: from_block.to_bigint(),
                    to_block: to_block.to_bigint(),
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
                "".to_owned()
            };

            for raw_campaign in raw_campaigns.into_iter() {
                if raw_campaign.create_event.reward_tokens.is_empty() {
                    Err(FetchNewCampaingsInBlocksRangeError::NoRewards)?;
                }

                if raw_campaign.create_event.reward_tokens.len()
                    != raw_campaign.create_event.reward_amounts.len()
                {
                    Err(FetchNewCampaingsInBlocksRangeError::InvalidRewards)?;
                }

                let parsed_id = raw_campaign.id.parse::<Bytes32>().map_err(|err| {
                    FetchNewCampaingsInBlocksRangeError::ParseSubgraphId(raw_campaign.id, err)
                })?;

                let parsed_target_chain_id = raw_campaign
                    .create_event
                    .chain_id
                    .to_biguint()
                    .ok_or(FetchNewCampaingsInBlocksRangeError::ParseTargetChainId)?;

                let mut rewards = vec![];
                for (raw_token, raw_amount) in raw_campaign
                    .create_event
                    .reward_tokens
                    .into_iter()
                    .zip(raw_campaign.create_event.reward_amounts.into_iter())
                {
                    let parsed_token = raw_token.parse::<Address>().map_err(|err| {
                        FetchNewCampaingsInBlocksRangeError::ParseRewardToken(raw_token, err)
                    })?;

                    let parsed_amount = raw_amount.to_biguint().ok_or(
                        FetchNewCampaingsInBlocksRangeError::NegativeAmount(raw_amount),
                    )?;

                    rewards.push(Reward {
                        chain_id: self.chain_id.clone(),
                        campaign_id: parsed_id.clone(),
                        token: parsed_token,
                        amount: parsed_amount,
                        recoverable: BigUint::zero(),
                    });
                }

                let raw_from = raw_campaign.create_event.from.to_string();
                let parsed_from = NaiveDateTime::parse_from_str(&raw_from, "%s")
                    .map_err(|err| FetchNewCampaingsInBlocksRangeError::ParseFrom(raw_from, err))?;

                let raw_to = raw_campaign.create_event.to.to_string();
                let parsed_to = NaiveDateTime::parse_from_str(&raw_to, "%s")
                    .map_err(|err| FetchNewCampaingsInBlocksRangeError::ParseFrom(raw_to, err))?;

                let parsed_pool =
                    raw_campaign
                        .create_event
                        .pool
                        .parse::<Address>()
                        .map_err(|err| {
                            FetchNewCampaingsInBlocksRangeError::ParsePool(
                                raw_campaign.create_event.pool,
                                err,
                            )
                        })?;

                campaigns_with_rewards.push((
                    Campaign {
                        chain_id: self.chain_id.clone(),
                        id: parsed_id.clone(),
                        from: parsed_from,
                        to: parsed_to,
                        update_block_number: None,
                        update_block_timestamp: None,
                        snapshot_block_timestamp: None,
                    },
                    Pool {
                        campaign_chain_id: self.chain_id.clone(),
                        campaign_id: parsed_id,
                        address: parsed_pool,
                        chain_id: parsed_target_chain_id,
                        tick: None,
                        amm: None,
                    },
                    rewards,
                ));
            }

            if last_id == "" {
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
        async fn fetch_factory_deployment_block(
            &self,
        ) -> Result<BlockNumberAndTime, FetchFactoryDeploymentBlockError>;

        async fn fetch_new_campaigns_in_blocks_range(
            &self,
            from_block: &BigUint,
            to_block: &BigUint,
        ) -> Result<Vec<(Campaign, Pool, Vec<Reward>)>, FetchNewCampaingsInBlocksRangeError>;
    }
}
