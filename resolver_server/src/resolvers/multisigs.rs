use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{
    types::{address::Address, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use reqwest_middleware::reqwest::StatusCode;
use warp::reject::Rejection;

use crate::db::Db;

pub struct MultisigsResolver {
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    data_sources: Arc<DataSourcesRegistry>,
}

impl MultisigsResolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        data_sources: Arc<DataSourcesRegistry>,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            db,
            data_sources,
        }
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
    ) -> Result<HashMap<Address, bool>, Rejection> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let cached = unwrap_or_api_error!(
            self.db
                .read_multisigs(
                    self.chain_type,
                    self.chain_id,
                    addresses.clone().into_iter().collect()
                )
                .await,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not read cached multisigs from the database"
        );

        let mut futures = FuturesUnordered::new();
        for address in addresses {
            if let Some(is_multisig) = cached.get(&address) {
                resolved.insert(address, *is_multisig);
            } else {
                for data_source in self.data_sources.multisigs(self.chain_type, self.chain_id) {
                    futures.push(
                        data_source
                            .is_multisig(address)
                            .map_ok(move |flag| (address, flag)),
                    );
                }
            }
        }

        if futures.is_empty() {
            return Ok(resolved);
        }

        let mut multisigs = vec![];
        while let Some(result) = futures.next().await {
            let (address, multisig) = unwrap_or_api_error!(
                result,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not fetch collaterals from data source on chain with type {} and id {}",
                self.chain_type,
                self.chain_id
            );

            if multisig {
                multisigs.push(address);
            }

            if let Some(previous_value) = resolved.get(&address) {
                if !previous_value && multisig {
                    resolved.insert(address, true);
                }
            } else {
                resolved.insert(address, multisig);
            }
        }

        unwrap_or_api_error!(
            self.db
                .write_multisigs(self.chain_type, self.chain_id, multisigs)
                .await,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not store cached resolved multisigs"
        );

        Ok(resolved)
    }
}
