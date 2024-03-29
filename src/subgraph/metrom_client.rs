use std::{num::NonZeroU32, pin::Pin, sync::Arc};

use async_stream::try_stream;
use chrono::NaiveDateTime;
use futures::Stream;
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use graphql_client::reqwest::post_graphql;
use num_bigint::ParseBigIntError;
use rustc_hex::FromHexError;
use thiserror::Error;

use super::{
    blocks_client::BlockNumberAndTime,
    queries::{
        factory_deployment_block, new_campaigns_in_blocks_range, FactoryDeploymentBlock,
        NewCampaignsInBlocksRange,
    },
    SubgraphClientError,
};
use crate::{
    commons::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    db::{
        models::{Campaign, Reward},
        Address, BigUint,
    },
};

#[derive(Error, Debug)]
pub enum FetchFactoryDeploymentBlockError {
    #[error("Network error")]
    Network(#[from] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Expected 1 factory to be returned, but {0} were received")]
    InconsistentFactoriesAmount(usize),
    #[error("Error while parsing string {0} to block number")]
    ParseNumber(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to block time")]
    ParseTime(String, #[source] chrono::ParseError),
}

#[derive(Error, Debug)]
pub enum StreamNewCampaingsInBlocksRangeError {
    #[error("Network error")]
    Network(#[from] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("No rewards for campaign")]
    NoRewards,
    #[error("Error while parsing {0} to reward token")]
    ParseRewardToken(String, #[source] FromHexError),
    #[error("Error while parsing {0} to reward amount")]
    ParseRewardAmount(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to campaign address")]
    ParseAddress(String, #[source] FromHexError),
    #[error("Error while parsing string {0} to campaign from")]
    ParseFrom(String, #[source] chrono::ParseError),
    #[error("Error while parsing string {0} to campaign to")]
    ParseTo(String, #[source] chrono::ParseError),
    #[error("Error while parsing string {0} to campaign creation block")]
    ParseCreationBlock(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to campaign pool address")]
    ParsePool(String, #[source] FromHexError),
}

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

    #[tracing::instrument(skip_all)]
    pub async fn fetch_factory_deployment_block(
        &self,
    ) -> Result<BlockNumberAndTime, FetchFactoryDeploymentBlockError> {
        self.rate_limiter.until_ready().await;

        let response = post_graphql::<FactoryDeploymentBlock, _>(
            &self.inner,
            self.url.clone(),
            factory_deployment_block::Variables {},
        )
        .await
        .map_err(|err| FetchFactoryDeploymentBlockError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchFactoryDeploymentBlockError::Errors(errors))?;
        }

        let raw_factories = response
            .data
            .ok_or(FetchFactoryDeploymentBlockError::NoData)?
            .factories;
        let raw_factories_len = raw_factories.len();
        if raw_factories_len == 0 || raw_factories_len > 1 {
            Err(FetchFactoryDeploymentBlockError::InconsistentFactoriesAmount(raw_factories_len))?
        }

        let raw_factory = raw_factories.first().unwrap();

        let number = raw_factory
            .transaction
            .block_number
            .parse::<BigUint>()
            .map_err(|err| {
                FetchFactoryDeploymentBlockError::ParseNumber(
                    raw_factory.transaction.block_number.clone(),
                    err,
                )
            })?;

        let time = NaiveDateTime::parse_from_str(raw_factory.transaction.timestamp.as_ref(), "%s")
            .map_err(|err| {
                FetchFactoryDeploymentBlockError::ParseTime(
                    raw_factory.transaction.timestamp.clone(),
                    err,
                )
            })?;

        Ok(BlockNumberAndTime { number, time })
    }

    #[tracing::instrument(skip_all, fields(from_block = %from_block, to_block = %to_block))]
    pub fn stream_new_campaigns_in_blocks_range<'a>(
        &'a self,
        from_block: &'a BigUint,
        to_block: &'a BigUint,
    ) -> Pin<
        Box<
            impl Stream<Item = Result<(Campaign, Vec<Reward>), StreamNewCampaingsInBlocksRangeError>>
                + 'a,
        >,
    > {
        Box::pin(try_stream! {
            let mut last_id = "".to_owned();

            loop {
                self.rate_limiter.until_ready().await;

                let response = post_graphql::<NewCampaignsInBlocksRange, _>(
                    &self.inner,
                    self.url.clone(),
                    new_campaigns_in_blocks_range::Variables {
                        from_block: from_block.to_string(),
                        to_block: to_block.to_string(),
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: last_id.clone()
                    },
                )
                    .await
                    .map_err(|err| StreamNewCampaingsInBlocksRangeError::Network(err))?;

                if let Some(errors) = response.errors {
                    Err(StreamNewCampaingsInBlocksRangeError::Errors(errors))?;
                }

                let raw_campaigns = response.data.ok_or(StreamNewCampaingsInBlocksRangeError::NoData)?.campaigns;
                let raw_campaigns_len = raw_campaigns.len();
                for raw_campaign in raw_campaigns.into_iter() {
                    last_id = raw_campaign.id.clone();

                    if raw_campaign.initialize_event.rewards.is_empty() {
                        Err(StreamNewCampaingsInBlocksRangeError::NoRewards)?;
                    }

                    let parsed_address = raw_campaign.id.parse::<Address>()
                        .map_err(|err| StreamNewCampaingsInBlocksRangeError::ParseAddress(
                            raw_campaign.id,
                            err
                        ))?;

                    let mut rewards = vec![];
                    for raw_reward in raw_campaign.initialize_event.rewards.iter() {
                        let raw_token = raw_reward.token.id.clone();
                        let parsed_token = raw_token
                            .parse::<Address>()
                            .map_err(|err| StreamNewCampaingsInBlocksRangeError::ParseRewardToken(
                                raw_token,
                                err
                            ))?;

                        let raw_amount = raw_reward.amount.clone();
                        let parsed_amount = raw_amount
                            .parse::<BigUint>()
                            .map_err(|err| StreamNewCampaingsInBlocksRangeError::ParseRewardAmount(
                                raw_amount,
                                err
                            ))?;

                        rewards.push(Reward {
                            chain_id: self.chain_id.clone(),
                            campaign_address: parsed_address,
                            token: parsed_token,
                            amount: parsed_amount
                        });
                    }

                    let parsed_from = NaiveDateTime::parse_from_str(raw_campaign.initialize_event.from.as_str(), "%s")
                        .map_err(|err| StreamNewCampaingsInBlocksRangeError::ParseFrom(
                            raw_campaign.initialize_event.from,
                            err
                        ))?;

                    let parsed_to = NaiveDateTime::parse_from_str(raw_campaign.initialize_event.to.as_str(), "%s")
                        .map_err(|err| StreamNewCampaingsInBlocksRangeError::ParseFrom(
                            raw_campaign.initialize_event.to,
                            err
                        ))?;

                    let parsed_pool = raw_campaign.initialize_event.pool.parse::<Address>()
                        .map_err(|err| StreamNewCampaingsInBlocksRangeError::ParsePool(
                            raw_campaign.initialize_event.pool,
                            err
                        ))?;

                    yield (
                        Campaign {
                            chain_id: self.chain_id.clone(),
                            address: parsed_address,
                            from: parsed_from,
                            to: parsed_to,
                            pool_address: parsed_pool,
                            pool_tick: None,
                            update_block: None,
                            amm: None,
                            epoch_tx_hash: None,
                        },
                        rewards
                    );
                }

                if raw_campaigns_len < SUBGRAPH_PAGE_SIZE as usize {
                    break;
                }
            }
        })
    }
}
