use std::collections::{HashMap, HashSet};

use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    types::{Address, BigUint, Token},
};
use thiserror::Error;

use super::{metrom_subgraph_schema as schema, SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};

// whitelisted reward tokens query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: Address,
    pub symbol: String,
    pub name: String,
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

// erc20 tokens query structs

#[derive(QueryVariables, Debug)]
struct Erc20TokensVariables {
    addresses: Option<Vec<Address>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "Erc20TokensVariables"
)]
struct Erc20TokensQuery {
    #[arguments(where: { id_in: $addresses })]
    tokens: Vec<SubgraphToken>,
}

pub struct SubgraphWhitelistedRewardToken {
    pub token: Token,
    pub minimum_rate: BigUint,
}

#[derive(Error, Debug)]
pub enum FetchWhitelistedRewardTokensError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
}

#[derive(Error, Debug)]
pub enum FetchErc20TokensError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
}

pub struct MetromSubgraphClient {
    chain_id: BigUint,
    inner: SubgraphClient,
}

impl MetromSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(
        chain_id: BigUint,
        url: U,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            chain_id,
            inner: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_whitelisted_reward_tokens(
        &self,
    ) -> Result<Vec<SubgraphWhitelistedRewardToken>, FetchWhitelistedRewardTokensError> {
        let response = self
            .inner
            .query(WhitelistedRewardTokenQuery::build(()))
            .await
            .map_err(FetchWhitelistedRewardTokensError::Query)?
            .whitelisted_reward_tokens;

        let mut whitelisted_reward_tokens = vec![];
        for data in response.into_iter() {
            whitelisted_reward_tokens.push(SubgraphWhitelistedRewardToken {
                token: Token {
                    chain_id: self.chain_id.clone(),
                    address: data.token.id,
                    symbol: data.token.symbol,
                    name: data.token.name,
                    decimals: data.token.decimals,
                },
                minimum_rate: data.minimum_rate,
            });
        }

        Ok(whitelisted_reward_tokens)
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_erc20_tokens(
        &self,
        addresses: HashSet<Address>,
    ) -> Result<HashMap<Address, Token>, FetchErc20TokensError> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let response = self
            .inner
            .query(Erc20TokensQuery::build(Erc20TokensVariables {
                addresses: Some(addresses.into_iter().collect()),
            }))
            .await
            .map_err(FetchErc20TokensError::Query)?;

        let mut out = HashMap::new();
        for token in response.tokens.into_iter() {
            out.insert(
                token.id,
                Token {
                    chain_id: self.chain_id.clone(),
                    address: token.id,
                    decimals: token.decimals,
                    name: token.name,
                    symbol: token.symbol,
                },
            );
        }

        Ok(out)
    }
}
