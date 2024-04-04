pub mod constants;
pub mod contracts;
pub mod s3_client;
pub mod subgraph;
pub mod types;
pub mod watcher;

use std::{collections::HashMap, env, fs::File, io, path::PathBuf, process::exit, sync::Arc};

use cron::Schedule;
use diesel::{Connection, ConnectionError};
use diesel_async::{
    async_connection_wrapper::AsyncConnectionWrapper,
    pooled_connection::{
        deadpool::{BuildError, Pool},
        AsyncDieselConnectionManager,
    },
    AsyncConnection, AsyncPgConnection, RunQueryDsl,
};
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use ethers::{
    middleware::SignerMiddleware,
    providers::{Http, Provider},
    signers::{LocalWallet, Signer, WalletError},
};
use num_traits::ToPrimitive;
use thiserror::Error;
use tokio::task::{JoinError, JoinSet};
use tracing::subscriber::SetGlobalDefaultError;
use tracing_subscriber::{
    filter::{FromEnvError, LevelFilter},
    EnvFilter, FmtSubscriber,
};

use crate::{
    contracts::metrom_campaigns_batch_updater::MetromCampaignsBatchUpdater,
    s3_client::S3Client,
    subgraph::{
        AmmSubgraphClient, BlocksSubgraphClient, MetromSubgraphClient, SubgraphClientError,
    },
    types::{Address, BigUint, ChainConfig, Config, UpdaterContract},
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
    let file = File::open(path).map_err(GetConfigError::Open)?;
    serde_yaml::from_reader(file).map_err(GetConfigError::Deserialize)
}

#[derive(Error, Debug)]
enum GetDbConnectionPoolError {
    #[error("Could not parse database connection string")]
    ParseUrl(#[source] url::ParseError),
    #[error("Could not connect to admin database")]
    AdminConnect(#[source] ConnectionError),
    #[error("Could not create application database")]
    CreateDatabase(#[source] diesel::result::Error),
    #[error("Could not grant privileges on application database")]
    GrantPrivileges(#[source] diesel::result::Error),
    #[error("Could not build connection pool")]
    BuildConnectionPool(#[source] BuildError),
}

async fn get_db_connection_pool(
    connection_string: &String,
) -> Result<Pool<AsyncPgConnection>, GetDbConnectionPoolError> {
    let pool = Pool::builder(AsyncDieselConnectionManager::<AsyncPgConnection>::new(
        connection_string,
    ))
    .build()
    .map_err(GetDbConnectionPoolError::BuildConnectionPool)?;

    if let Err(err) = pool.get().await {
        let parsed_url = connection_string
            .parse::<reqwest::Url>()
            .map_err(GetDbConnectionPoolError::ParseUrl)?;

        let database = parsed_url.path().chars().skip(1).collect::<String>();
        let database = database.as_str();
        let username = parsed_url.username();
        tracing::debug!(
            database,
            error = ?err,
            "Error connecting to database, trying to create it",
        );

        // connect to "postgres" database
        let mut pg_db_parsed_url = parsed_url.clone();
        pg_db_parsed_url.set_path("postgres");
        let mut pg_db_connection = AsyncPgConnection::establish(pg_db_parsed_url.as_str())
            .await
            .map_err(GetDbConnectionPoolError::AdminConnect)?;

        // create database
        diesel::sql_query(format!("CREATE DATABASE \"{}\";", database))
            .execute(&mut pg_db_connection)
            .await
            .map_err(|err| GetDbConnectionPoolError::CreateDatabase(err))?;

        // grant privileges
        diesel::sql_query(format!(
            "GRANT ALL PRIVILEGES ON DATABASE \"{}\" TO \"{}\";",
            database, username
        ))
        .execute(&mut pg_db_connection)
        .await
        .map_err(|err| GetDbConnectionPoolError::GrantPrivileges(err))?;
    }

    Ok(pool)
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
            tracing::debug!("Running pending migrations");
            async_wrapper.run_pending_migrations(MIGRATIONS).unwrap();
    }).await
}

#[derive(Error, Debug)]
enum GetUpdaterContractError {
    #[error("Could not build updater wallet from private key")]
    UpdaterWallet(#[source] WalletError),
    #[error("Could not build RPC provider")]
    Provider(#[source] url::ParseError),
}

async fn get_updater_contract(
    chain_id: &BigUint,
    rpc_url: String,
    updater_pk: String,
    address: Address,
) -> Result<UpdaterContract, GetUpdaterContractError> {
    let updater_wallet = updater_pk
        .parse::<LocalWallet>()
        .map_err(GetUpdaterContractError::UpdaterWallet)?
        .with_chain_id(chain_id.to_u64().unwrap());
    let provider =
        Provider::<Http>::try_from(rpc_url.clone()).map_err(GetUpdaterContractError::Provider)?;
    let signer = Arc::new(SignerMiddleware::new(provider, updater_wallet));
    Ok(MetromCampaignsBatchUpdater::new(address.0, signer))
}

#[derive(Error, Debug)]
enum StartChainWatcherError {
    #[error("Could not build blocks subgraph client")]
    BlocksSubgraphClient(#[source] SubgraphClientError),
    #[error("Could not build Metrom subgraph client")]
    MetromSubgraphClient(#[source] SubgraphClientError),
    #[error("Could not build AMM subgraph client")]
    AmmSubgraphClient(#[source] SubgraphClientError),
    #[error("Could not parse update schedule")]
    UpdateSchedule(#[source] cron::error::Error),
    #[error("Could not parse epoch schedule")]
    EpochSchedule(#[source] cron::error::Error),
    #[error("Could not get updater contract")]
    UpdaterContract(#[source] GetUpdaterContractError),
}

async fn start_chain_watcher(
    db_connection_pool: Pool<AsyncPgConnection>,
    s3_client: Arc<S3Client>,
    chain_id: BigUint,
    config: ChainConfig,
) -> Result<(), StartChainWatcherError> {
    println!("{}", chain_id);

    let blocks_subgraph_client = BlocksSubgraphClient::new(config.subgraphs.blocks)
        .map(Arc::new)
        .map_err(StartChainWatcherError::BlocksSubgraphClient)?;
    let metrom_subgraph_client =
        MetromSubgraphClient::new(chain_id.clone(), config.subgraphs.metrom)
            .map(Arc::new)
            .map_err(StartChainWatcherError::MetromSubgraphClient)?;
    let mut amm_subgraph_clients = vec![];
    for (amm, subgraph_url) in config.subgraphs.amms.into_iter() {
        let client = AmmSubgraphClient::new(chain_id.clone(), amm, subgraph_url)
            .map(Arc::new)
            .map_err(StartChainWatcherError::AmmSubgraphClient)?;
        amm_subgraph_clients.push(client);
    }

    let update_schedule = config
        .update_schedule
        .parse::<Schedule>()
        .map_err(StartChainWatcherError::UpdateSchedule)?;
    let epoch_schedule = config
        .epoch_schedule
        .parse::<Schedule>()
        .map_err(StartChainWatcherError::EpochSchedule)?;
    let updater_contract = get_updater_contract(
        &chain_id,
        config.rpc_url,
        config.updater_private_key,
        config.batch_updater_contract_address,
    )
    .await
    .map_err(StartChainWatcherError::UpdaterContract)?;
    watch(
        db_connection_pool.clone(),
        s3_client.clone(),
        Arc::new(updater_contract),
        chain_id,
        update_schedule,
        epoch_schedule,
        config.reorg_offset,
        blocks_subgraph_client,
        metrom_subgraph_client,
        Arc::new(amm_subgraph_clients),
    )
    .await;

    Ok(())
}

async fn start_chain_watchers(
    db_connection_pool: Pool<AsyncPgConnection>,
    s3_client: Arc<S3Client>,
    configs: HashMap<BigUint, ChainConfig>,
) {
    let mut join_set = JoinSet::new();
    for (chain_id, chain_config) in configs.into_iter() {
        join_set.spawn(start_chain_watcher(
            db_connection_pool.clone(),
            s3_client.clone(),
            chain_id,
            chain_config,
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
    let s3_client = unwrap_or_exit_with_message!(
        S3Client::new(config.environment, config.s3)
            .await
            .map(Arc::new),
        |err| tracing::error!(error=?err,"Could not get S3 client")
    );
    let db_connection_pool = unwrap_or_exit_with_message!(
        get_db_connection_pool(&config.db_connection_string).await,
        |err| tracing::error!(error=?err,"Could not get database connection pool")
    );
    unwrap_or_exit_with_message!(
        run_migrations(config.db_connection_string).await,
        |err| tracing::error!(error = ?err, "Could not execute pending migrations")
    );
    start_chain_watchers(db_connection_pool, s3_client, config.chain_configs).await;
}
