pub mod constants;
pub mod contracts;
pub mod db;
pub mod s3;
pub mod subgraph;
pub mod types;
pub mod watcher;

use std::{collections::HashMap, env, fs::File, io, path::PathBuf, process::exit, sync::Arc};

use cron::Schedule;
use db::MetromDb;
use diesel::Connection;
use diesel_async::{async_connection_wrapper::AsyncConnectionWrapper, AsyncPgConnection};
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use ethers::{
    middleware::SignerMiddleware,
    providers::{Http, Provider},
    signers::{LocalWallet, Signer, WalletError},
};
use num_traits::ToPrimitive;
use subgraph::AmmSubgraphOps;
use thiserror::Error;
use tokio::task::{JoinError, JoinSet};
use tracing::subscriber::SetGlobalDefaultError;
use tracing_subscriber::{
    filter::{FromEnvError, LevelFilter},
    EnvFilter, FmtSubscriber,
};

use crate::{
    contracts::metrom::Metrom,
    db::Db,
    s3::S3Client,
    subgraph::{
        AmmSubgraphClient, BlocksSubgraphClient, MetromSubgraphClient, SubgraphClientError,
    },
    types::{Address, BigUint, ChainConfig, Config, MetromContract},
    watcher::watch,
};

const MIGRATIONS: EmbeddedMigrations = embed_migrations!("./migrations");

macro_rules! unwrap_or_exit_with_message {
    ($res:expr, $before_exit:expr) => {{
        let result = $res;
        if let Err(err) = result {
            $before_exit(err);
            std::process::exit(1);
        } else {
            result.unwrap()
        }
    }};
}

#[derive(Error, Debug)]
enum SetupTracingError {
    #[error("Could not setup env filter")]
    EnvFilter(#[source] FromEnvError),
    #[error("Could not setup global default subscriber")]
    Subscriber(#[source] SetGlobalDefaultError),
}

fn setup_tracing() -> Result<(), SetupTracingError> {
    let tracing_env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env()
        .map_err(SetupTracingError::EnvFilter)?;

    let subscriber = FmtSubscriber::builder()
        .json()
        .with_target(false)
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(true)
        .finish();

    tracing::subscriber::set_global_default(subscriber).map_err(SetupTracingError::Subscriber)
}

#[derive(Error, Debug)]
enum GetConfigError {
    #[error("Could not get base project dir")]
    ProjectDir,
    #[error("Could not open config file")]
    Open(#[source] io::Error),
    #[error("Could not deserialize config")]
    Deserialize(#[source] serde_yaml::Error),
}

async fn get_config() -> Result<Config, GetConfigError> {
    let path = if let Some(alt_config_path) = env::var("CONFIG_PATH").ok() {
        let mut path = PathBuf::new();
        path.push(alt_config_path);
        path
    } else {
        directories::ProjectDirs::from("xyz", "metrom", "backend")
            .map(|dirs| PathBuf::from(dirs.config_dir()))
            .ok_or(GetConfigError::ProjectDir)?
    };

    tracing::info!(path = path.to_str(), "Reading config");
    let file = File::open(path).map_err(GetConfigError::Open)?;

    serde_yaml::from_reader(file).map_err(GetConfigError::Deserialize)
}

async fn run_migrations(db_connection_string: String) -> Result<(), JoinError> {
    tokio::task::spawn_blocking(move || {
        tracing::debug!("Getting wrapped, migration-running, database connection");
            let mut async_wrapper: AsyncConnectionWrapper<AsyncPgConnection> =
                match AsyncConnectionWrapper::establish(&db_connection_string) {
                    Ok(res) => res,
                    Err(err) => {
                        tracing::error!(error = ?err, "Could not get wrapped database connection necessary to run any pending migrations");
                        exit(1);
                    }
                };
            tracing::info!("Running pending migrations");
            async_wrapper.run_pending_migrations(MIGRATIONS).unwrap();            
    }).await
}

fn get_amm_subgraph_clients(
    config: &Config,
) -> Result<Arc<Vec<Arc<AmmSubgraphClient>>>, SubgraphClientError> {
    let mut amm_subgraph_clients = vec![];

    tracing::info!("Getting AMM subgraph clients");
    for (chain_id, chain_config) in config.chain_configs.iter() {
        for (amm, url) in chain_config.subgraphs.amms.iter() {
            amm_subgraph_clients.push(
                AmmSubgraphClient::new(chain_id.clone(), amm.clone(), url.clone()).map(Arc::new)?,
            );
        }
    }

    Ok(Arc::new(amm_subgraph_clients))
}

#[derive(Error, Debug)]
enum GetMetromContractError {
    #[error("Could not build updater wallet from private key")]
    UpdaterWallet(#[source] WalletError),
    #[error("Could not build RPC provider")]
    Provider(#[source] url::ParseError),
}

async fn get_metrom_contract(
    chain_id: &BigUint,
    rpc_url: String,
    updater_pk: String,
    address: Address,
) -> Result<MetromContract, GetMetromContractError> {
    tracing::info!("Getting Metrom contract");

    let updater_wallet = updater_pk
        .parse::<LocalWallet>()
        .map_err(GetMetromContractError::UpdaterWallet)?
        .with_chain_id(chain_id.to_u64().unwrap());

    let provider =
        Provider::<Http>::try_from(rpc_url.clone()).map_err(GetMetromContractError::Provider)?;

    let signer = Arc::new(SignerMiddleware::new(provider, updater_wallet));

    Ok(Metrom::new(address.0, signer))
}

#[derive(Error, Debug)]
enum StartChainWatcherError {
    #[error("Could not build blocks subgraph client")]
    BlocksSubgraphClient(#[source] SubgraphClientError),
    #[error("Could not build Metrom subgraph client")]
    MetromSubgraphClient(#[source] SubgraphClientError),
    #[error("Could not parse update schedule")]
    UpdateSchedule(#[source] cron::error::Error),
    #[error("Could not parse epoch schedule")]
    EpochSchedule(#[source] cron::error::Error),
    #[error("Could not get updater contract")]
    UpdaterContract(#[source] GetMetromContractError),
}

async fn start_chain_watcher<D: MetromDb, A: AmmSubgraphOps>(
    db: D,
    s3: Arc<S3Client>,
    chain_id: BigUint,
    config: ChainConfig,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
) -> Result<(), StartChainWatcherError> {
    let blocks_subgraph_client = BlocksSubgraphClient::new(config.subgraphs.blocks)
        .map(Arc::new)
        .map_err(StartChainWatcherError::BlocksSubgraphClient)?;

    let metrom_subgraph_client =
        MetromSubgraphClient::new(chain_id.clone(), config.subgraphs.metrom)
            .map(Arc::new)
            .map_err(StartChainWatcherError::MetromSubgraphClient)?;

    let update_schedule = config
        .update_schedule
        .parse::<Schedule>()
        .map_err(StartChainWatcherError::UpdateSchedule)?;

    let epoch_schedule = config
        .epoch_schedule
        .parse::<Schedule>()
        .map_err(StartChainWatcherError::EpochSchedule)?;

    let updater_contract = get_metrom_contract(
        &chain_id,
        config.rpc_url,
        config.updater_private_key,
        config.metrom_contract_address,
    )
    .await
    .map_err(StartChainWatcherError::UpdaterContract)?;

    tracing::info!("Starting chain watcher for chain id {}", chain_id);
    watch(
        db.clone(),
        s3.clone(),
        Arc::new(updater_contract),
        chain_id,
        update_schedule,
        epoch_schedule,
        config.reorg_offset,
        blocks_subgraph_client,
        metrom_subgraph_client,
        amm_subgraph_clients.clone(),
    )
    .await;

    Ok(())
}

async fn start_chain_watchers<D: MetromDb, A: AmmSubgraphOps>(
    db: D,
    s3: Arc<S3Client>,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
    configs: HashMap<BigUint, ChainConfig>,
) {
    let mut join_set = JoinSet::new();
    for (chain_id, chain_config) in configs.into_iter() {
        let cloned_db = db.clone();
        join_set.spawn(start_chain_watcher(
            cloned_db,
            s3.clone(),
            chain_id,
            chain_config,
            amm_subgraph_clients.clone(),
        ));
    }

    while let Some(join_result) = join_set.join_next().await {
        tracing::error!(result = ?join_result, "A chain watcher unexpectedly stopped");
        exit(1);
    }
}

pub async fn start() {
    unwrap_or_exit_with_message!(setup_tracing(), |err| println!(
        "Could not setup tracing: {:?}",
        err
    ));
    let config = unwrap_or_exit_with_message!(
        get_config().await,
        |err| tracing::error!(error=?err,"Could not read config")
    );
    let amm_subgraph_clients = unwrap_or_exit_with_message!(
        get_amm_subgraph_clients(&config),
        |err| tracing::error!(error=?err,"Could not get AMM subgraph clients")
    );
    let s3 = unwrap_or_exit_with_message!(
        S3Client::new(config.environment, config.s3)
            .await
            .map(Arc::new),
        |err| tracing::error!(error=?err,"Could not get S3 client")
    );
    let db = unwrap_or_exit_with_message!(
        Db::connect(&config.db_connection_string).await,
        |err| tracing::error!(error=?err,"Could not get database connection pool")
    );
    unwrap_or_exit_with_message!(
        run_migrations(config.db_connection_string).await,
        |err| tracing::error!(error = ?err, "Could not execute pending migrations")
    );
    start_chain_watchers(db, s3, amm_subgraph_clients, config.chain_configs).await;
}
