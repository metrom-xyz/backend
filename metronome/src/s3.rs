use std::fmt::Debug;

use aws_config::Region;
use aws_credential_types::Credentials;
use aws_sdk_s3::{
    operation::{
        copy_object::CopyObjectError, head_object::HeadObjectError, put_object::PutObjectError,
    },
    primitives::ByteStream,
    Client, Config,
};
use chrono::NaiveDateTime;
use metrom_commons::Campaign;
use serde::Serialize;
use thiserror::Error;

use crate::types::{Environment, S3Config};

const JSON_MIME_TYPE: &str = "application/json";
const SNAPSHOT_KEY: &str = "snapshot";
const META_KEY: &str = "meta";

#[derive(Serialize)]
struct Meta {
    pub timestamp: i64,
}

#[derive(Error, Debug)]
pub enum NewError {
    #[error("Could not determine S3 region")]
    Region,
}

#[derive(Error, Debug)]
pub enum ExistsError {
    #[error("Could not convert returned error to AWS service error")]
    Convert,
    #[error("Could not check whether the key exists or not")]
    S3(#[source] aws_sdk_s3::error::SdkError<HeadObjectError>),
}

#[derive(Error, Debug)]
pub enum PutJsonObjectError {
    #[error("Could not serialize JSON object")]
    Serialize(#[source] serde_json::Error),
    #[error("Could not upload object to bucket")]
    Upload(#[source] aws_sdk_s3::error::SdkError<PutObjectError>),
}

#[derive(Error, Debug)]
pub enum UploadSnapshotError {
    #[error("Could not check whether a previous snapshot exists or not")]
    SnapshotExists(#[source] ExistsError),
    #[error("Could not backup old snapshot")]
    BackupSnapshot(#[source] aws_sdk_s3::error::SdkError<CopyObjectError>),
    #[error("Could not upload meta object to S3 bucket")]
    UploadMeta(#[source] PutJsonObjectError),
    #[error(
        "Could not upload snapshot object after meta object has been updated, this is an inconsistent state"
    )]
    UploadSnapshot(#[source] PutJsonObjectError),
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

    pub async fn upload_snapshot<J: Serialize>(
        &self,
        campaign: &Campaign,
        timestamp: &NaiveDateTime,
        snapshot: &J,
    ) -> Result<(), UploadSnapshotError> {
        let env_prefix = self.environment.get_s3_prefix();
        let campaign_chain_id = campaign.chain_id.clone();
        let campaign_id = campaign.id.clone();
        let timestamp = timestamp.and_utc().timestamp();

        let base_key = format!("{env_prefix}/{campaign_chain_id}/{campaign_id}");
        let meta_key = format!("{base_key}/{META_KEY}.json");
        let snapshot_key = format!("{base_key}/{SNAPSHOT_KEY}.json");

        if self
            .exists(snapshot_key.clone())
            .await
            .map_err(UploadSnapshotError::SnapshotExists)?
        {
            let backup_key = format!("{base_key}/backups/{timestamp}.json");
            self.copy_object(snapshot_key.clone(), backup_key)
                .await
                .map_err(UploadSnapshotError::BackupSnapshot)?;
        }

        self.put_json_object(meta_key, &Meta { timestamp })
            .await
            .map_err(UploadSnapshotError::UploadMeta)?;
        self.put_json_object(snapshot_key, snapshot)
            .await
            .map_err(UploadSnapshotError::UploadSnapshot)
    }

    async fn exists(&self, key: String) -> Result<bool, ExistsError> {
        if let Err(err) = self
            .inner
            .head_object()
            .bucket(self.bucket.clone())
            .key(key)
            .send()
            .await
        {
            if err
                .as_service_error()
                .ok_or(ExistsError::Convert)?
                .is_not_found()
            {
                Ok(false)
            } else {
                Err(ExistsError::S3(err))
            }
        } else {
            Ok(true)
        }
    }

    async fn copy_object(
        &self,
        from_key: String,
        to_key: String,
    ) -> Result<(), aws_sdk_s3::error::SdkError<CopyObjectError>> {
        self.inner
            .copy_object()
            .content_type(JSON_MIME_TYPE)
            .bucket(self.bucket.clone())
            .copy_source(format!("{}/{}", self.bucket.clone(), from_key.clone()))
            .key(to_key)
            .send()
            .await?;

        Ok(())
    }

    async fn put_json_object<J: Serialize>(
        &self,
        key: String,
        json: &J,
    ) -> Result<(), PutJsonObjectError> {
        let serialized = serde_json::to_string(json).map_err(PutJsonObjectError::Serialize)?;
        self.inner
            .put_object()
            .content_type(JSON_MIME_TYPE)
            .bucket(self.bucket.clone())
            .key(key)
            .body(ByteStream::from(serialized.into_bytes()))
            .send()
            .await
            .map_err(PutJsonObjectError::Upload)?;

        Ok(())
    }
}
