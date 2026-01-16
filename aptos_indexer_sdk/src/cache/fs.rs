use std::{
    fs::{self, File},
    io::ErrorKind,
};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::{cache::CachedEventsSource, events_source::EventsBatch};

#[derive(Debug, Serialize, Deserialize)]
pub struct BatchMetadata {
    pub from_version: u64,
    pub to_version: u64,
}

impl BatchMetadata {
    pub fn to_file_name(&self) -> String {
        format!("{}-{}.json", self.from_version, self.to_version)
    }
}

#[derive(Serialize, Deserialize)]
pub struct CacheMetadata {
    pub hash: String,
    pub to_version: u64,
    pub batches: Vec<BatchMetadata>,
}

#[derive(Serialize, Deserialize)]
pub struct Cache {
    metadata_path: String,
    data_path: String,
    metadata: CacheMetadata,
}

impl Cache {
    pub fn get_or_create(base_path: &str, hash: String) -> anyhow::Result<Self> {
        let metadata_path = format!("{base_path}/_metadata.json");

        let metadata = match File::open(&metadata_path) {
            Ok(file) => {
                let metadata: CacheMetadata =
                    serde_json::from_reader(file).context("Could not read cache metadata")?;

                metadata
            }
            Err(err) => match err.kind() {
                ErrorKind::NotFound => {
                    let metadata = CacheMetadata {
                        to_version: 0,
                        hash: hash.clone(),
                        batches: vec![],
                    };

                    let mut file: File = File::create(&metadata_path)
                        .context("Could not create filesystem cache metadata")?;
                    serde_json::to_writer(&mut file, &metadata).with_context(|| {
                        format!("Could not write initial filesystem cache metadata")
                    })?;

                    metadata
                }
                _ => anyhow::bail!(
                    "Could not load filesystem cache metadata at path {metadata_path}"
                ),
            },
        };

        let data_path = format!("{base_path}/data");
        if !fs::exists(&data_path).context("Could not check if data path exists")? {
            fs::create_dir(&data_path).context("Could not create data directory")?;
        }

        let mut cache = Self {
            metadata_path,
            data_path,
            metadata,
        };

        if cache.metadata.hash != hash {
            fs::remove_dir_all(&cache.data_path)
                .context("Could not remove invalidated cached data")?;
            fs::create_dir(&cache.data_path).context("Could not create data directory")?;

            cache.metadata.to_version = 0;
            cache.metadata.batches = vec![];
            cache.persist_metadata().context(
                "Could not persist updated filesystem cache metadata after invalidation",
            )?;
        }

        Ok(cache)
    }

    pub fn batches_amount(&self) -> usize {
        self.metadata.batches.len()
    }

    pub fn persist_metadata(&self) -> anyhow::Result<()> {
        let mut file = File::create(&self.metadata_path).with_context(|| {
            format!(
                "Could not load filesystem cache metadata at path {}",
                self.metadata_path
            )
        })?;
        serde_json::to_writer(&mut file, &self.metadata)
            .context("Could not write updated filesystem cache metadata")
    }
}

pub struct FsCachedEventsSource {
    cache: Cache,
    max_batch_idx: usize,
    next_batch_idx: usize,
}

impl FsCachedEventsSource {
    pub fn new(base_path: String, hash: String) -> anyhow::Result<Self> {
        let cache = Cache::get_or_create(&base_path, hash)
            .with_context(|| format!("Could not load cache at path {base_path}"))?;

        let batches_amount = cache.batches_amount();

        Ok(Self {
            max_batch_idx: if batches_amount == 0 {
                0
            } else {
                batches_amount - 1
            },
            next_batch_idx: 0,
            cache,
        })
    }
}

#[async_trait::async_trait]
impl CachedEventsSource for FsCachedEventsSource {
    fn is_empty(&self) -> bool {
        self.max_batch_idx == 0
    }

    fn end_version(&self) -> anyhow::Result<u64> {
        Ok(self.cache.metadata.to_version)
    }

    async fn next_batch(&mut self) -> anyhow::Result<Option<EventsBatch>> {
        if self.next_batch_idx == self.max_batch_idx {
            return Ok(None);
        }

        let next_batch_metadata = self
            .cache
            .metadata
            .batches
            .get(self.next_batch_idx)
            .with_context(|| {
                format!("Could not get next batch at index {}", self.next_batch_idx)
            })?;
        let next_batch_path = format!(
            "{}/{}",
            self.cache.data_path,
            next_batch_metadata.to_file_name()
        );
        let file = File::open(&next_batch_path).with_context(|| {
            format!(
                "Could not load filesystem cached batch for range {} to {}",
                next_batch_metadata.from_version, next_batch_metadata.to_version
            )
        })?;

        let next_batch: EventsBatch = serde_json::from_reader(file).with_context(|| {
            format!(
                "Could not deserialize filesystem cached batch for range {} to {}",
                next_batch_metadata.from_version, next_batch_metadata.to_version
            )
        })?;

        self.next_batch_idx += 1;

        Ok(Some(next_batch))
    }

    async fn append_batch(&mut self, batch: &EventsBatch) -> anyhow::Result<()> {
        let batch_metadata = BatchMetadata {
            from_version: batch.from_version,
            to_version: batch.to_version,
        };
        let file_name = batch_metadata.to_file_name();

        let mut file = File::create(&format!("{}/{}", self.cache.data_path, file_name))
            .with_context(|| format!("Could not create filesystem cached batch {file_name}"))?;
        serde_json::to_writer(&mut file, &batch)
            .with_context(|| format!("Could not write filesystem cached batch {file_name}"))?;

        self.cache.metadata.to_version = batch_metadata.to_version;
        self.cache.metadata.batches.push(batch_metadata);
        self.cache
            .persist_metadata()
            .context("Could not persist updated filesystem cache metadata")
    }
}
