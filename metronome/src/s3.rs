use std::{fmt::Debug, num::NonZeroU32};

use alloy::primitives::{hex::ToHexExt, B256};
use aws_config::{retry::RetryConfig, Region};
use aws_credential_types::Credentials;
use aws_sdk_s3::{
    error::SdkError,
    operation::{get_object::GetObjectError, head_object::HeadObjectError},
    Client, Config,
};
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use metrom_commons::{
    clients::{RETRY_POLICY_MAX_RETRY_BOUND_SECONDS, RETRY_POLICY_MIN_RETRY_BOUND_SECONDS},
    types::specification::Specification,
};
use thiserror::Error;
use tracing::Instrument;

use crate::{
    constants::{MAX_SPECIFICATION_LENGTH, S3_MAX_RPS},
    types::config::S3Config,
};

#[derive(Error, Debug)]
pub enum FetchSpecificationError {
    #[error("Error while checking if the specification with key {0} exists on S3")]
    Head(String, #[source] SdkError<HeadObjectError>),
    #[error("Could not fetch content length for existing specification with key {0}")]
    NoContentLength(String),
    #[error("The campaign specification is {0} bytes in size, {MAX_SPECIFICATION_LENGTH} is the maximum allowed")]
    TooLarge(i64),
    #[error("Could not fetch specification with key {0} from S3")]
    Get(String, #[source] SdkError<GetObjectError>),
    #[error("Could not read body for specification with key {0}")]
    ReadBody(
        String,
        #[source] aws_smithy_types::byte_stream::error::Error,
    ),
    #[error("Could not deserialize specification with key {0}")]
    Deserialize(String, #[source] serde_json::Error),
}

pub struct S3Client {
    bucket: String,
    inner: aws_sdk_s3::Client,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

#[cfg_attr(test, mockall::automock)]
impl S3Client {
    pub fn new(config: S3Config) -> Self {
        Self {
            bucket: config.bucket,
            inner: Client::from_conf(
                Config::builder()
                    .endpoint_url(config.endpoint)
                    .region(Region::new(config.region))
                    .credentials_provider(Credentials::from_keys(
                        config.access_key_id,
                        config.secret_access_key,
                        None,
                    ))
                    .retry_config(
                        RetryConfig::standard()
                            .with_initial_backoff(RETRY_POLICY_MIN_RETRY_BOUND_SECONDS)
                            .with_max_backoff(RETRY_POLICY_MAX_RETRY_BOUND_SECONDS)
                            .with_max_attempts(3),
                    )
                    .build(),
            ),
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(S3_MAX_RPS).unwrap(),
            )),
        }
    }

    pub async fn fetch_specification(
        &self,
        specification: B256,
    ) -> Result<Specification, FetchSpecificationError> {
        let key = specification.encode_hex();

        self.rate_limiter.until_ready().in_current_span().await;
        let head = self
            .inner
            .head_object()
            .bucket(self.bucket.clone())
            .key(key.clone())
            .send()
            .in_current_span()
            .await
            .map_err(|err| FetchSpecificationError::Head(key.clone(), err))?;

        let content_length = head
            .content_length
            .ok_or(FetchSpecificationError::NoContentLength(key.clone()))?;
        if content_length > MAX_SPECIFICATION_LENGTH {
            Err(FetchSpecificationError::TooLarge(content_length))?
        }

        self.rate_limiter
            .until_ready()
            .in_current_span()
            .in_current_span()
            .await;
        let bytes = self
            .inner
            .get_object()
            .bucket(self.bucket.clone())
            .key(key.clone())
            .send()
            .in_current_span()
            .await
            .map_err(|err| FetchSpecificationError::Get(key.clone(), err))?
            .body
            .collect()
            .in_current_span()
            .await
            .map_err(|err| FetchSpecificationError::ReadBody(key.clone(), err))?
            .into_bytes();

        serde_json::from_slice::<Specification>(&bytes)
            .map_err(|err| FetchSpecificationError::Deserialize(key, err))
    }
}
