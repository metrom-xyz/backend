use std::{fmt::Debug, num::NonZeroU32};

use async_trait::async_trait;
use aws_config::Region;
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
use metrom_commons::types::Bytes32;
#[cfg(test)]
use mockall::automock;
use thiserror::Error;

use crate::types::{S3Config, Specification};

const MAX_SPECIFICATION_LENGTH: i64 = 5120; // 5 kibibytes
const RPS: u32 = 5;

#[derive(Error, Debug)]
pub enum FetchSpecificationError {
    #[error("Error while checking if the specification with key {0} exists on S3")]
    Head(Bytes32, #[source] SdkError<HeadObjectError>),
    #[error("Could not fetch content length for existing specification with key {0}")]
    NoContentLength(Bytes32),
    #[error("The campaign specification is {0} bytes in size, {MAX_SPECIFICATION_LENGTH} is the maximum allowed")]
    TooLarge(i64),
    #[error("Could not fetch specification with key {0} from S3")]
    Get(Bytes32, #[source] SdkError<GetObjectError>),
    #[error("Could not read body for specification with key {0}")]
    ReadBody(
        Bytes32,
        #[source] aws_smithy_types::byte_stream::error::Error,
    ),
    #[error("Could not deserialize specification with key {0}")]
    Deserialize(Bytes32, #[source] serde_json::Error),
}

#[async_trait]
#[cfg_attr(test, automock)]
pub trait S3: Send + Sync + 'static {
    async fn fetch_specification(
        &self,
        key: Bytes32,
    ) -> Result<Specification, FetchSpecificationError>;
}

pub struct S3Client {
    bucket: String,
    inner: aws_sdk_s3::Client,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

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
                    .build(),
            ),
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(RPS).unwrap())),
        }
    }
}

#[async_trait]
impl S3 for S3Client {
    async fn fetch_specification(
        &self,
        key: Bytes32,
    ) -> Result<Specification, FetchSpecificationError> {
        self.rate_limiter.until_ready().await;
        let head = self
            .inner
            .head_object()
            .bucket(self.bucket.clone())
            .key(key)
            .send()
            .await
            .map_err(|err| FetchSpecificationError::Head(key, err))?;

        let content_length = head
            .content_length
            .ok_or(FetchSpecificationError::NoContentLength(key))?;
        if content_length > MAX_SPECIFICATION_LENGTH {
            Err(FetchSpecificationError::TooLarge(content_length))?
        }

        self.rate_limiter.until_ready().await;
        let bytes = self
            .inner
            .get_object()
            .bucket(self.bucket.clone())
            .key(key)
            .send()
            .await
            .map_err(|err| FetchSpecificationError::Get(key, err))?
            .body
            .collect()
            .await
            .map_err(|err| FetchSpecificationError::ReadBody(key, err))?
            .into_bytes();

        serde_json::from_slice::<Specification>(&bytes)
            .map_err(|err| FetchSpecificationError::Deserialize(key, err))
    }
}
