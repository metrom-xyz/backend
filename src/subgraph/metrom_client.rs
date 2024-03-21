use std::{
    num::NonZeroU32,
    pin::Pin,
    str::FromStr,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use anyhow::Context;
use async_stream::try_stream;
use bigdecimal::BigDecimal;
use ethers::types::Address;
use futures::Stream;
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use graphql_client::{reqwest::post_graphql, GraphQLQuery};

use crate::{
    commons::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    db::{models::Campaign, DbAddress},
};

type BigInt = String;
type Bytes = String;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/metrom-subgraph/schema.json",
    query_path = "graphql-schemas/metrom-subgraph/factory-deployment-block-number.gql"
)]
struct FactoryDeploymentBlockNumber;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/metrom-subgraph/schema.json",
    query_path = "graphql-schemas/metrom-subgraph/new-campaigns-in-blocks-range.gql"
)]
struct NewCampaignsInBlocksRange;

pub struct MetromSubgraphClient {
    pub chain_id: u32,
    url: reqwest::Url,
    inner: Arc<reqwest::Client>,
    rate_limiter:
        Arc<RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>>,
}

impl MetromSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(chain_id: u32, url: U) -> anyhow::Result<Self> {
        Ok(Self {
            chain_id,
            url: url
                .into_url()
                .context("Could not parse Metrom subgraph URL")?,
            inner: Arc::new(
                reqwest::Client::builder()
                    .timeout(SUBGRAPH_TIMEOUT)
                    .build()
                    .context("Could not build inner reqwest client for Metrom subgraph")?,
            ),
            rate_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(SUBGRAPH_MAX_RPS).unwrap(),
            ))),
        })
    }

    pub async fn fetch_factory_deployment_block_number(&self) -> anyhow::Result<u64> {
        self.rate_limiter.until_ready().await;

        let response = post_graphql::<FactoryDeploymentBlockNumber, _>(
            &self.inner,
            self.url.clone(),
            factory_deployment_block_number::Variables {},
        )
        .await
        .context("Failed to fetch factory deployment block number")?;

        if let Some(errors) = response.errors {
            Err(anyhow::anyhow!(format!(
                "Error while fetching factory deployment block number: {:?}",
                errors
            )))?;
        }

        let raw_factories = response
            .data
            .context("No data returned while fetching factory deployment block")?
            .factories;
        let raw_factories_len = raw_factories.len();
        if raw_factories_len == 0 || raw_factories_len > 1 {
            Err(anyhow::anyhow!(
                "Expected 1 factory to be returned from query, but {} were received",
                raw_factories_len
            ))?
        }

        raw_factories
            .first()
            .unwrap()
            .transaction
            .block_number
            .parse::<u64>()
            .context("Could not parse factory creation block number")
    }

    pub fn stream_new_campaigns_in_blocks_range(
        &self,
        from_block: u64,
        to_block: u64,
    ) -> anyhow::Result<Pin<Box<impl Stream<Item = anyhow::Result<Campaign>>>>> {
        let rate_limiter = self.rate_limiter.clone();
        let inner_client = self.inner.clone();
        let url = self.url.clone();
        let chain_id: BigDecimal = self.chain_id.into();

        let mut last_id = "".to_owned();

        Ok(Box::pin(try_stream! {
            loop {
                rate_limiter.until_ready().await;

                let response = post_graphql::<NewCampaignsInBlocksRange, _>(
                    &inner_client,
                    url.clone(),
                    new_campaigns_in_blocks_range::Variables {
                        from_block: from_block.to_string(),
                        to_block: to_block.to_string(),
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: last_id.clone()
                    },
                )
                    .await
                    .context(format!(
                        "Failed to fetch new campaigns from block {} to {}",
                        from_block,
                        to_block,
                    ))?;

                if let Some(errors) = response.errors {
                    Err(anyhow::anyhow!(format!(
                        "Error while fetching new campaigns from block {} to {}: {:?}",
                        from_block,
                        to_block,
                        errors
                    )))?;
                }

                let raw_campaigns = response.data.context(format!("No data while fetching new campaigns from block {} to {}", from_block, to_block))?.campaigns;
                let raw_campaigns_len = raw_campaigns.len();
                for raw_campaign in raw_campaigns.into_iter() {
                    last_id = raw_campaign.id.clone();

                    let parsed_address = raw_campaign.id.parse::<Address>().context("Could not parse campaign address")?;

                    let parsed_from = raw_campaign.from;
                    let parsed_from = parsed_from.parse::<u64>().context(format!("Could not parse campaign from timestamp {parsed_from}"))?;
                    let parsed_from = UNIX_EPOCH + Duration::from_secs(parsed_from);

                    let parsed_to = raw_campaign.to;
                    let parsed_to = parsed_to.parse::<u64>().context(format!("Could not parse campaign to timestamp {parsed_to}"))?;
                    let parsed_to = UNIX_EPOCH + Duration::from_secs(parsed_to);

                    let parsed_creation_block = BigDecimal::from_str(raw_campaign.transaction.block_number.as_ref()).context("Could not parse campaign creation block")?;

                    yield Campaign {
                        chain_id: chain_id.clone(),
                        address: DbAddress(parsed_address),
                        from: parsed_from,
                        to: parsed_to,
                        creation_block: parsed_creation_block,
                        update_block: None,
                        amm: None,
                        epoch_tx_hash: None,
                    };
                }

                if raw_campaigns_len < SUBGRAPH_PAGE_SIZE as usize {
                    break;
                }
            }
        }))
    }
}
