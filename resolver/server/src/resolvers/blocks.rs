use chrono::NaiveDateTime;
use metrom_commons::{
    clients::{blocks::RpcBlocksClient, get_chain_http_provider},
    subgraphs::blocks::BlocksSubgraphClient,
    types::LightBlock,
};
use moka::future::Cache;
use std::{sync::Arc, time::Duration};

enum Inner {
    Subgraph {
        safe_block_offset: i32,
        client: BlocksSubgraphClient,
    },
    Rpc(RpcBlocksClient),
}

pub struct BlocksResolver {
    cache: Cache<NaiveDateTime, LightBlock>,
    inner: Inner,
}

impl BlocksResolver {
    pub fn new_subgraph_based(
        cache_ttl: Duration,
        subgraph_url: String,
        safe_block_offset: i32,
        timeout: Duration,
        max_rps: u32,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            cache: Cache::builder().time_to_live(cache_ttl).build(),
            inner: Inner::Subgraph {
                safe_block_offset,
                client: BlocksSubgraphClient::new(subgraph_url, timeout, max_rps)?,
            },
        })
    }

    pub async fn new_rpc_based(
        cache_ttl: Duration,
        chain_id: i32,
        rpc_url: String,
        block_production_interval_millis: u64,
        max_rps: u32,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            cache: Cache::builder().time_to_live(cache_ttl).build(),
            inner: Inner::Rpc(
                RpcBlocksClient::new(
                    get_chain_http_provider(chain_id, rpc_url).map(Arc::new)?,
                    block_production_interval_millis,
                    max_rps,
                )
                .await?,
            ),
        })
    }

    pub async fn resolve_latest_safe(&self) -> anyhow::Result<LightBlock> {
        Ok(match self.inner {
            Inner::Subgraph {
                ref client,
                ref safe_block_offset,
            } => client.fetch_latest_block(*safe_block_offset).await?,
            Inner::Rpc(ref client) => client.fetch_latest_safe_block().await?,
        })
    }

    pub async fn resolve_at(&self, timestamp: NaiveDateTime) -> anyhow::Result<LightBlock> {
        if let Some(block) = self.cache.get(&timestamp).await {
            Ok(block)
        } else {
            let block = match self.inner {
                Inner::Subgraph { ref client, .. } => client.fetch_block_at(timestamp).await?,
                Inner::Rpc(ref client) => client.fetch_block_at(timestamp).await?,
            };

            self.cache.insert(timestamp, block.clone()).await;

            Ok(block)
        }
    }
}
