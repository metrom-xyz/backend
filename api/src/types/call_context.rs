use std::sync::Arc;

use anyhow::Context;
use metrom_commons::types::{ByChainTypeAndId, chain_type::ChainType};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;

use crate::{
    clients::{turtle::TurtleApiClient, yield_seeker::YieldSeekerApiClient},
    db::Db,
};

pub struct ChainContext {
    pub pools_minimum_usd_tvl: f64,
    pub data_sources: Arc<DataSourcesRegistry>,
}

pub struct CallContext {
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
    pub turtle: Option<Arc<TurtleApiClient>>,
    pub yield_seeker: Option<Arc<YieldSeekerApiClient>>,
    pub projects: Vec<String>,
    pub chain_context: ByChainTypeAndId<ChainContext>,
}

impl CallContext {
    pub fn chain_context_by_type_and_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> anyhow::Result<&ChainContext> {
        self.chain_context
            .get(&chain_type)
            .with_context(|| format!("No call context available for chain type {chain_type}"))?
            .get(&chain_id)
            .with_context(|| {
                format!(
                    "No call context available for chain type {chain_type} and chain id {chain_id}"
                )
            })
    }
}
