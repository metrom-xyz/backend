use cynic::{QueryBuilder, QueryFragment};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    traits::ToPrimitive,
    types::{Address, BigUint},
};
use thiserror::Error;

use crate::utils::{humanize_token_amount, HumanizeTokenAmountError};

use super::{metrom_subgraph_schema as schema, SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};

// whitelisted reward tokens query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: Address,
    pub decimals: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "WhitelistedRewardToken")]
struct WhitelistedRewardToken {
    token: SubgraphToken,
    minimum_rate: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Query")]
struct WhitelistedRewardTokenQuery {
    whitelisted_reward_tokens: Vec<WhitelistedRewardToken>,
}

pub struct SubgraphWhitelistedRewardToken {
    pub token_address: Address,
    pub minimum_rate: f64,
}

#[derive(Error, Debug)]
pub enum FetchWhitelistedRewardTokensError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("An error occurred when converting decimals {0} to u32")]
    ConvertDecimals(BigUint),
    #[error("An error occurred when humanizing a whitelisted reward token rate")]
    HumanizeRate(#[source] HumanizeTokenAmountError),
}

pub struct MetromSubgraphClient(SubgraphClient);

impl MetromSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_whitelisted_reward_tokens(
        &self,
    ) -> Result<Vec<SubgraphWhitelistedRewardToken>, FetchWhitelistedRewardTokensError> {
        let response = self
            .0
            .query(WhitelistedRewardTokenQuery::build(()))
            .await
            .map_err(FetchWhitelistedRewardTokensError::Query)?
            .whitelisted_reward_tokens;

        let mut whitelisted_reward_tokens = vec![];
        for data in response.into_iter() {
            let decimals = data.token.decimals.clone().to_u32().ok_or(
                FetchWhitelistedRewardTokensError::ConvertDecimals(data.token.decimals),
            )?;

            let minimum_rate = humanize_token_amount(data.minimum_rate, decimals)
                .map_err(FetchWhitelistedRewardTokensError::HumanizeRate)?;

            whitelisted_reward_tokens.push(SubgraphWhitelistedRewardToken {
                token_address: data.token.id,
                minimum_rate,
            });
        }

        Ok(whitelisted_reward_tokens)
    }
}
