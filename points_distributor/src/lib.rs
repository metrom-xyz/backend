mod constants;
mod data_sources;
mod db;
mod distributor;
mod tasks;
mod types;
mod utils;

use std::{collections::HashMap, process, sync::Arc};

use constants::RESOLVER_TIMEOUT;
use futures::{FutureExt, StreamExt, stream::FuturesUnordered};
use metrom_commons::{clients::coingecko::CoingeckoClient, cron_scheduler::CronScheduler};
use metrom_data_sources::{
    registry::{DataSourceConfig, DataSourcesRegistry},
    traits::amm::full_range_liquidity::FullRangeLiquidityProcessableAmmDataSource,
};
use metrom_resolver_client::ResolverClient;
use tracing::{Instrument, error_span};

use crate::{
    data_sources::{amms::curve::CurveSubgraphClient, chateau::ChateauSubgraphClient},
    db::{Db, Queryable},
    tasks::UpdateCampaignsParams,
    types::config::Config,
};

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not connect to the database");

    let resolver_client = ResolverClient::new(config.resolver_url, RESOLVER_TIMEOUT)
        .map(Arc::new)
        .unwrap_or_else(|err| panic!("Could not instantiate resolver client: {err:?}"));

    let coingecko_client = CoingeckoClient::new(config.coingecko_api_key)
        .map(Arc::new)
        .unwrap_or_else(|err| panic!("Could not instantiate Coingecko client: {err:?}"));

    let mut tasks = FuturesUnordered::new();
    for (chain_type, chains) in config.chains {
        for (chain_id, chain_config) in chains {
            let mut liquidity_land_configs = HashMap::new();
            let mut data_sources_registry_builder = DataSourcesRegistry::builder();
            let mut curves_registry: HashMap<
                String,
                Box<dyn FullRangeLiquidityProcessableAmmDataSource>,
            > = HashMap::new();
            let mut chateaus_registry: HashMap<String, ChateauSubgraphClient> = HashMap::new();

            for (brand, config) in chain_config.data_sources.liquity_v2s {
                if let Some(config) = config.liquidity_land {
                    liquidity_land_configs.insert(brand.clone(), config);
                }

                data_sources_registry_builder
                    .with_liquity_v2(
                        chain_type,
                        chain_id,
                        brand.clone(),
                        config.source,
                    )
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not add Liquity v2 protocol {brand} to protocols subgraph registry: {err:?}"
                        )
                    });
            }

            for (pool_id, source) in chain_config.data_sources.swaps {
                data_sources_registry_builder
                    .with_swaps(chain_type, chain_id, pool_id, source)
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not add swaps AMM protocol for pool with id {pool_id}: {err:?}"
                        )
                    });
            }

            for (brand, config) in chain_config.data_sources.dexes {
                let amm = config.amm.clone();
                data_sources_registry_builder
                    .with_dex(chain_type, chain_id, brand.clone(), config)
                    .await
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not add AMM protocol {brand} with AMM {amm} to AMM liquidity subgraph registry: {err:?}"
                        )
                    });
            }

            for (brand, source) in chain_config.data_sources.gmx_v1s {
                data_sources_registry_builder
                    .with_gmx_v1(chain_type, chain_id, brand.clone(), source)
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not add GMX v1 protocol {brand} with to subgraph registry: {err:?}"
                        )
                    });
            }

            for (slug, source) in chain_config.data_sources.curves {
                curves_registry.insert(slug.clone(), match source {
                    DataSourceConfig::Api { url, .. } => Box::new(CurveSubgraphClient::new(url).unwrap_or_else(|err| {
                        panic!(
                            "Could not add Curve with slug {slug} to Curves registry: {err:?}"
                        )
                    })),
                    _ => panic!("Curve data sources only support the subgraph type")
                });
            }

            for (brand, source) in chain_config.data_sources.odysseys {
                data_sources_registry_builder
                    .with_odyssey(chain_type, chain_id, brand.clone(), source)
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not add GMX v1 protocol {brand} with to subgraph registry: {err:?}"
                        )
                    });
            }

            for (brand, source) in chain_config.data_sources.chateaus {
                chateaus_registry.insert(brand.clone(), match source {
                    DataSourceConfig::Api { url, .. } => ChateauSubgraphClient::new(url).unwrap_or_else(|err| {
                        panic!(
                            "Could not add Chateau with brand {brand} to Chateaus registry: {err:?}"
                        )
                    }),
                    _ => panic!("Chateau data sources only support the subgraph type")
                });
            }

            let stored_campaigns = db
                .store_campaigns(chain_type, chain_id, chain_config.campaigns)
                .await
                .expect("Could not store campaigns to the database");
            let stored_liquidity_land_config = db
                .store_liquidity_land_configs(chain_type, chain_id, liquidity_land_configs.clone())
                .await
                .expect("Could not store campaigns to the database");
            tracing::info!(
                "Stored {stored_campaigns} new campaigns and {stored_liquidity_land_config} new Liquidity Land configs for chain {chain_id}"
            );

            tasks.push(
                CronScheduler::start(
                    config.update_schedule.clone(),
                    UpdateCampaignsParams {
                        db: db.clone(),
                        chain_type,
                        chain_id,
                        coingecko_ids: chain_config.coingecko_ids,
                        coingecko_client: coingecko_client.clone(),
                        resolver: resolver_client.clone(),
                        data_sources_registry: Arc::new(data_sources_registry_builder.build()),
                        curves_registry: Arc::new(curves_registry),
                        chateaus_registry: Arc::new(chateaus_registry),
                        liquidity_land_configs,
                    },
                    move |_, params| {
                        async move {
                        if let Err(err) = tasks::update_campaigns_in_chain_for_brand(params)
                            .instrument(error_span!("update-campaigns", chain = chain_id))
                            .await
                        {
                            tracing::error!(
                                "An error occurred while executing a campaigns update task: {err:?}"
                            )
                        }
                    }
                    .in_current_span()
                    .boxed()
                    },
                )
                .expect("Could not setup cron-scheduled campaigns update task"),
            )
        }
    }

    if let Some(res) = tasks.next().await {
        tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
        process::exit(1);
    }
}
