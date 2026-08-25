use std::{
    collections::{HashMap, HashSet},
    fmt::Debug,
    num::ParseIntError,
    time::Duration,
};

use alloy::hex::ToHexExt;
use chrono::NaiveDateTime;
use metrom_chain_adapter_commons::UpdateWhitelistedTokenRatesRequestBody;
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::{BlockNumberAndTimestamp, address::Address, amm::Amm, amm_pool_id::AmmPoolId},
};
use serde::{Serialize, de::DeserializeOwned};
use thiserror::Error;

// reexport this stuff
pub use metrom_chain_adapter_commons::{
    ConcentratedLiquidityAmmPool, ConcentratedLiquidityAmmPoolToken, DistributeRewardsBundle,
    SetMinimumTokenRateBundle, Token, WhitelistedTokenRates,
};

#[derive(Error, Debug)]
pub enum ChainAdapterError {
    #[error("An error occurred sending the request")]
    Network(#[source] reqwest_middleware::Error),
    #[error("An error occurred sending the request")]
    Response(#[source] reqwest_middleware::reqwest::Error),
    #[error("Could not deserialize the given response")]
    Deserialize(#[source] reqwest_middleware::reqwest::Error),
    #[error("Could not decode the given response")]
    Decode(#[source] ParseIntError),
}

pub struct ChainAdapterClient {
    base_url: String,
    client: RetryableReqwestClient,
}

impl ChainAdapterClient {
    pub fn new(
        chain_id: i32,
        url: String,
        timeout: Duration,
    ) -> Result<Self, reqwest_middleware::reqwest::Error> {
        Ok(Self {
            base_url: format!("{url}/v1/{chain_id}"),
            client: get_retryable_http_client(timeout)?,
        })
    }

    async fn get<O: DeserializeOwned>(&self, resource: String) -> Result<O, ChainAdapterError> {
        self.client
            .get(format!("{}{}", self.base_url, resource))
            .send()
            .await
            .map_err(ChainAdapterError::Network)?
            .json::<O>()
            .await
            .map_err(ChainAdapterError::Deserialize)
    }

    async fn post<B: Serialize>(&self, resource: String, body: B) -> Result<(), ChainAdapterError> {
        let _ = self
            .client
            .post(format!("{}{}", self.base_url, resource))
            .json(&body)
            .send()
            .await
            .map_err(ChainAdapterError::Network)?
            .error_for_status()
            .map_err(ChainAdapterError::Response)?;
        Ok(())
    }

    pub async fn fetch_latest_safe_block(
        &self,
    ) -> Result<BlockNumberAndTimestamp, ChainAdapterError> {
        self.get("/blocks/latest-safe".into()).await
    }

    pub async fn fetch_block_at(
        &self,
        timestamp: NaiveDateTime,
    ) -> Result<BlockNumberAndTimestamp, ChainAdapterError> {
        self.get(format!("/blocks/{}", timestamp.and_utc().timestamp()))
            .await
    }

    pub async fn fetch_tokens_metadata(
        &self,
        addresses: HashSet<Address>,
    ) -> Result<HashMap<Address, Token>, ChainAdapterError> {
        self.get(format!(
            "/tokens/metadata?addresses={}",
            encode_query_vector(addresses)
        ))
        .await
    }

    pub async fn fetch_concentrated_amm_pools(
        &self,
        amm: Amm,
        ids: HashSet<AmmPoolId>,
    ) -> Result<HashMap<AmmPoolId, ConcentratedLiquidityAmmPool>, ChainAdapterError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.get(format!(
            "/amm-pools/concentrated?amm={amm}&ids={}",
            encode_query_vector(ids)
        ))
        .await
    }

    pub async fn fetch_circulating_supplies(
        &self,
        addresses: HashSet<Address>,
    ) -> Result<HashMap<Address, alloy::primitives::U256>, ChainAdapterError> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }
        self.get(format!(
            "/tokens/circulating-supplies?addresses={}",
            encode_query_vector(addresses)
        ))
        .await
    }

    pub async fn fetch_is_contract_batch(
        &self,
        addresses: HashSet<Address>,
    ) -> Result<HashMap<Address, bool>, ChainAdapterError> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }
        self.get(format!(
            "/addresses/is-contract?addresses={}",
            encode_query_vector(addresses)
        ))
        .await
    }

    pub async fn fetch_whitelisted_token_rates(
        &self,
        reward_token_addresses: HashSet<Address>,
        fee_token_addresses: HashSet<Address>,
    ) -> Result<WhitelistedTokenRates, ChainAdapterError> {
        self.get(format!(
            "/tokens/whitelisted/rates?rewardTokenAddresses={}&feeTokenAddresses={}",
            encode_query_vector(reward_token_addresses),
            encode_query_vector(fee_token_addresses)
        ))
        .await
    }

    pub async fn update_whitelisted_token_rates(
        &self,
        reward_token_updates: Vec<SetMinimumTokenRateBundle>,
        fee_token_updates: Vec<SetMinimumTokenRateBundle>,
    ) -> Result<(), ChainAdapterError> {
        self.post(
            "/tokens/whitelisted/rates".into(),
            UpdateWhitelistedTokenRatesRequestBody {
                reward_tokens: reward_token_updates,
                fee_tokens: fee_token_updates,
            },
        )
        .await
    }

    pub async fn distribute_rewards(
        &self,
        updates: Vec<DistributeRewardsBundle>,
    ) -> Result<(), ChainAdapterError> {
        self.post("/campaigns/distributions".into(), updates).await
    }
}

fn encode_query_vector<I: ToHexExt>(items: HashSet<I>) -> String {
    items
        .into_iter()
        .map(|address| address.encode_hex_with_prefix())
        .collect::<Vec<String>>()
        .join(",")
}
