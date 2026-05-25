use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use anyhow::Context;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_commons::AddressClassification;
use moka::future::Cache;

use crate::db::Db;

pub struct AddressesResolver {
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    data_sources: Arc<DataSourcesRegistry>,
    eoa_cache: Cache<Address, ()>,
}

impl AddressesResolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        data_sources: Arc<DataSourcesRegistry>,
        eoa_cache_ttl: Duration,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            db,
            data_sources,
            eoa_cache: Cache::builder().time_to_live(eoa_cache_ttl).build(),
        }
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
        chain_adapter_client: &ChainAdapterClient,
    ) -> anyhow::Result<HashMap<Address, AddressClassification>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        // 1. DB hits = addresses already known to be contracts (with cached
        //    `is_multisig`). Anything not present is either an EOA, a
        //    contract we haven't seen yet, or a counterfactual multisig.
        let known_contracts = self
            .db
            .read_contract_addresses(
                self.chain_type,
                self.chain_id,
                addresses.iter().copied().collect(),
            )
            .await
            .context("Could not read cached contract addresses from the database")?;

        let mut resolved = HashMap::with_capacity(addresses.len());
        for (address, is_multisig) in &known_contracts {
            resolved.insert(
                *address,
                AddressClassification {
                    is_contract: true,
                    is_multisig: *is_multisig,
                },
            );
        }

        let mut missing: HashSet<Address> = HashSet::with_capacity(addresses.len());
        for address in addresses {
            if known_contracts.contains_key(&address) {
                continue;
            }
            if self.eoa_cache.contains_key(&address) {
                resolved.insert(
                    address,
                    AddressClassification {
                        is_contract: false,
                        is_multisig: false,
                    },
                );
            } else {
                missing.insert(address);
            }
        }

        if missing.is_empty() {
            return Ok(resolved);
        }

        let (is_contract_flags, multisig_flags) = futures::future::try_join(
            chain_adapter_client
                .fetch_is_contract_batch(missing.clone())
                .map_err(anyhow::Error::from)
                .map_err(|err| {
                    err.context(format!(
                        "Could not fetch is-contract flags from chain adapter for chain with type {} and id {}",
                        self.chain_type, self.chain_id
                    ))
                }),
            self.fetch_multisig_flags(&missing),
        )
        .await?;

        let mut to_persist: HashMap<Address, bool> = HashMap::new();
        let mut to_cache_as_eoa: Vec<Address> = Vec::new();
        for address in missing {
            let on_chain_contract = is_contract_flags.get(&address).copied().unwrap_or(false);
            let is_multisig = multisig_flags.get(&address).copied().unwrap_or(false);
            let is_contract = on_chain_contract || is_multisig;

            resolved.insert(
                address,
                AddressClassification {
                    is_contract,
                    is_multisig,
                },
            );

            if is_contract {
                to_persist.insert(address, is_multisig);
            } else {
                to_cache_as_eoa.push(address);
            }
        }

        self.db
            .write_contract_addresses(self.chain_type, self.chain_id, to_persist)
            .await
            .context("Could not persist newly-classified contract addresses")?;

        for address in to_cache_as_eoa {
            self.eoa_cache.insert(address, ()).await;
        }

        Ok(resolved)
    }

    async fn fetch_multisig_flags(
        &self,
        addresses: &HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, bool>> {
        let mut futures = FuturesUnordered::new();
        for address in addresses {
            for data_source in self.data_sources.multisigs(self.chain_type, self.chain_id) {
                let address = *address;
                futures.push(
                    data_source
                        .is_multisig(address)
                        .map_ok(move |flag| (address, flag)),
                );
            }
        }

        let mut multisig_flags: HashMap<Address, bool> = HashMap::new();
        while let Some(result) = futures.next().await {
            let (address, is_multisig) = result.with_context(|| {
                format!(
                    "Could not classify multisig status on chain with type {} and id {}",
                    self.chain_type, self.chain_id
                )
            })?;
            let entry = multisig_flags.entry(address).or_insert(false);
            *entry = *entry || is_multisig;
        }

        Ok(multisig_flags)
    }
}
