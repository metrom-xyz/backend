use std::fmt::Debug;

use aws_config::Region;
use aws_credential_types::Credentials;
use aws_sdk_s3::{
    operation::put_object::{PutObjectError as S3PutObjectError, PutObjectOutput},
    primitives::ByteStream,
    Client, Config,
};
use serde::Serialize;
use thiserror::Error;

use crate::commons::{Environment, S3Config};

#[derive(Error, Debug)]
pub enum NewError {
    #[error("Could not determine S3 region")]
    Region,
}

#[derive(Error, Debug)]
pub enum PutObjectError {
    #[error("Could not upload object into bucket")]
    Upload(#[source] aws_sdk_s3::error::SdkError<S3PutObjectError>),
    #[error("Could not serialize JSON")]
    SerializeJson(#[source] serde_json::Error),
}

pub struct S3Client {
    environment: Environment,
    bucket: String,
    inner: aws_sdk_s3::Client,
}

impl S3Client {
    pub async fn new(environment: Environment, config: S3Config) -> Result<Self, NewError> {
        let inner = Client::from_conf(
            Config::builder()
                .endpoint_url(config.endpoint)
                .region(Region::new(config.region))
                .credentials_provider(Credentials::from_keys(
                    config.access_key_id,
                    config.secret_access_key,
                    None,
                ))
                .build(),
        );

        Ok(Self {
            environment,
            bucket: config.bucket,
            inner,
        })
    }

    pub async fn put_json<S: Into<String>, J: Serialize>(
        &self,
        key: S,
        json: J,
    ) -> Result<PutObjectOutput, PutObjectError> {
        let key: String = key.into();
        let key = if key.starts_with("/") {
            format!("{}{}", self.environment.get_s3_prefix(), key)
        } else {
            format!("{}/{}", self.environment.get_s3_prefix(), key)
        };

        let json = serde_json::to_string(&json).map_err(PutObjectError::SerializeJson)?;

        self.inner
            .put_object()
            .content_type("application/json")
            .bucket(self.bucket.clone())
            .key(key)
            .body(ByteStream::from(json.into_bytes()))
            .send()
            .await
            .map_err(PutObjectError::Upload)
    }
}
