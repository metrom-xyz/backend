use std::{fmt::Debug, num::NonZeroU32};

use alloy::primitives::B256;
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use metrom_commons::clients::get_retryable_http_client;
use reqwest::IntoUrl;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing::Instrument;

use crate::constants::{DATA_MANAGER_MAX_RPS, DATA_MANAGER_TIMEOUT};

#[derive(Serialize, Deserialize)]
struct WrappedHash {
    pub hash: B256,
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
}

pub struct DataManagerClient {
    url: reqwest::Url,
    bearer: String,
    inner: reqwest_middleware::ClientWithMiddleware,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

#[cfg_attr(test, mockall::automock)]
impl DataManagerClient {
    pub async fn new<U: IntoUrl + 'static>(url: U, jwt: String) -> Result<Self, NewError> {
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

    pub async fn persist_hash(&self, hash: B256) -> Result<(), PersistHashError> {
        self.rate_limiter.until_ready().in_current_span().await;
        self.inner
            .post(
                self.url
                    .clone()
                    .join("/data/persistent")
                    .map_err(PersistHashError::Url)?,
            )
            .header("authorization", self.bearer.clone())
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .json(&WrappedHash { hash })
            .send()
            .in_current_span()
            .await
            .map_err(PersistHashError::Send)?;

        Ok(())
    }

    pub async fn persist_snapshot<J: Serialize + Sized + 'static>(
        &self,
        snapshot: J,
    ) -> Result<B256, PersistLeavesError> {
        self.rate_limiter.until_ready().in_current_span().await;
        Ok(self
            .inner
            .post(
                self.url
                    .clone()
                    .join("/data/snapshots")
                    .map_err(PersistLeavesError::Url)?,
            )
            .header("authorization", self.bearer.clone())
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .json(&snapshot)
            .send()
            .await
            .map_err(PersistLeavesError::Send)?
            .json::<WrappedHash>()
            .in_current_span()
            .await
            .map_err(PersistLeavesError::Deserialize)?
            .hash)
    }
}
