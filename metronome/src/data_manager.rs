use std::{fmt::Debug, num::NonZeroU32, time::Duration};

use async_trait::async_trait;
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use metrom_commons::{
    clients::get_retryable_http_client,
    types::{Bytes, Bytes32, Bytes32FromBytesError, Leaf},
};
#[cfg(test)]
use mockall::automock;
use reqwest::IntoUrl;
use serde::{Deserialize, Serialize};
use thiserror::Error;

const DATA_MANAGER_TIMEOUT: Duration = Duration::from_secs(10);
const DATA_MANAGER_MAX_RPS: u32 = 5;

#[derive(Serialize, Deserialize)]
struct WrappedHash {
    pub hash: Bytes,
}

#[derive(Error, Debug)]
pub enum NewError {
    #[error("Could not parse URL")]
    Url(#[source] reqwest::Error),
    #[error("Could not build inner reqwest client from URL")]
    InnerClient(#[source] reqwest::Error),
}

#[derive(Error, Debug)]
pub enum PersistHashError {
    #[error("Could not construct request URL")]
    Url(#[source] url::ParseError),
    #[error("Could not persist hash through the data manager service")]
    Send(#[source] reqwest_middleware::Error),
}

#[derive(Error, Debug)]
pub enum PersistLeavesError {
    #[error("Could not construct request URL")]
    Url(#[source] url::ParseError),
    #[error("Could not persist leaves through the data manager service")]
    Send(#[source] reqwest_middleware::Error),
    #[error("Could not deserialize the response")]
    Deserialize(#[source] reqwest::Error),
    #[error("Could not convert the response hash to bytes32")]
    ToBytes32(#[source] Bytes32FromBytesError),
}

#[async_trait]
#[cfg_attr(test, automock)]
pub trait DataManager: Send + Sync + 'static {
    async fn persist_hash(&self, hash: Bytes32) -> Result<(), PersistHashError>;

    async fn persist_leaves(&self, leaves: &Vec<Leaf>) -> Result<Bytes32, PersistLeavesError>;
}

pub struct DataManagerClient {
    url: reqwest::Url,
    bearer: String,
    inner: reqwest_middleware::ClientWithMiddleware,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

impl DataManagerClient {
    pub async fn new<U: IntoUrl>(url: U, jwt: String) -> Result<Self, NewError> {
        Ok(Self {
            url: url.into_url().map_err(NewError::Url)?,
            bearer: format!("Bearer {jwt}"),
            inner: get_retryable_http_client(DATA_MANAGER_TIMEOUT)
                .map_err(NewError::InnerClient)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(DATA_MANAGER_MAX_RPS).unwrap(),
            )),
        })
    }
}

#[async_trait]
impl DataManager for DataManagerClient {
    async fn persist_hash(&self, hash: Bytes32) -> Result<(), PersistHashError> {
        self.rate_limiter.until_ready().await;
        self.inner
            .post(
                self.url
                    .clone()
                    .join("/data/persistent")
                    .map_err(PersistHashError::Url)?,
            )
            .header("authorization", self.bearer.clone())
            .header("content-type", "application/json")
            .json(&WrappedHash { hash: hash.into() })
            .send()
            .await
            .map_err(PersistHashError::Send)?;

        Ok(())
    }

    async fn persist_leaves(&self, leaves: &Vec<Leaf>) -> Result<Bytes32, PersistLeavesError> {
        self.rate_limiter.until_ready().await;
        self.inner
            .post(
                self.url
                    .clone()
                    .join("/data/leaves")
                    .map_err(PersistLeavesError::Url)?,
            )
            .header("authorization", self.bearer.clone())
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .json(leaves)
            .send()
            .await
            .map_err(PersistLeavesError::Send)?
            .json::<WrappedHash>()
            .await
            .map_err(PersistLeavesError::Deserialize)?
            .hash
            .try_into()
            .map_err(PersistLeavesError::ToBytes32)
    }
}
