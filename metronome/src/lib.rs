pub mod constants;
pub mod contracts;
pub mod data_manager;
pub mod db;
pub mod s3;
pub mod subgraph;
pub mod tasks;
pub mod types;
pub mod utils;

use std::{collections::HashMap, env, fs::File, io, path::PathBuf, process::exit, sync::Arc};

use cron::Schedule;
use data_manager::{DataManager, DataManagerClient};
use db::MetromDb;
use ethers::{
    contract::{Multicall, MulticallError, MulticallVersion},
    middleware::SignerMiddleware,
    providers::{Http, Provider},
    signers::{LocalWallet, Signer as EthersSigner, WalletError},
};
use metrom_commons::{
    clients::defillama::DefiLlamaClient,
    types::{Address, BigUint},
};
use num_traits::ToPrimitive;
use s3::{S3Client, S3};
use subgraph::AmmSubgraphOps;
use thiserror::Error;
use tokio::{sync::Mutex, task::JoinSet};
use tracing::subscriber::SetGlobalDefaultError;
use tracing_subscriber::{
    filter::{FromEnvError, LevelFilter},
    EnvFilter, FmtSubscriber,
};
use types::{MulticallContract, Signer, WhitelistedRewardToken};

use crate::{
    contracts::metrom::Metrom,
    db::Db,
    subgraph::{
        AmmSubgraphClient, BlocksSubgraphClient, MetromSubgraphClient, SubgraphClientError,
    },
    types::{ChainConfig, Config, MetromContract},
};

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
enum GetMulticallContractError {
    #[error("Could not build random wallet from private key")]
    RandomWallet(#[source] WalletError),
    #[error("Could not build RPC provider")]
    Provider(#[source] url::ParseError),
    #[error("Could not build multicall contract")]
    Build(#[source] MulticallError<Signer>),
}

async fn get_multicall_contract(
    chain_id: &BigUint,
    rpc_url: String,
    address: Address,
) -> Result<MulticallContract, GetMulticallContractError> {
    tracing::info!("Getting multicall contract");

    // we use a random pk because we need a signer for typing reasons even though
    // we don't actually to post anything on-chain through the multicall
    let updater_wallet = "0000000000000000000000000000000000000000000000000000000000000001"
        .parse::<LocalWallet>()
        .map_err(GetMulticallContractError::RandomWallet)?
        .with_chain_id(chain_id.to_u64().unwrap());

    let provider =
        Provider::<Http>::try_from(rpc_url.clone()).map_err(GetMulticallContractError::Provider)?;

    let signer = Arc::new(SignerMiddleware::new(provider, updater_wallet));

    Ok(Multicall::new(signer, Some(*address))
        .await
        .map_err(GetMulticallContractError::Build)?
        .version(MulticallVersion::Multicall3))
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
}

async fn start_chain_campaigns_updater<D: MetromDb, DM: DataManager, S: S3, A: AmmSubgraphOps>(
    db: D,
    s3: Arc<S>,
    data_manager_client: Arc<DM>,
    chain_id: BigUint,
    config: ChainConfig,
    metrom_contract: Arc<MetromContract>,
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

    let snapshot_schedule = config
        .snapshot_schedule
        .parse::<Schedule>()
        .map_err(StartChainWatcherError::EpochSchedule)?;

    tracing::info!("Starting chain campaigns watcher for chain id {}", chain_id);
    tasks::update_campaigns(
        db.clone(),
        s3.clone(),
        data_manager_client.clone(),
        metrom_contract,
        chain_id,
        update_schedule,
        snapshot_schedule,
        config.reorg_offset,
        blocks_subgraph_client,
        metrom_subgraph_client,
        amm_subgraph_clients.clone(),
    )
    .await;

    Ok(())
}

async fn start_chain_whitelisted_reward_tokens_updater(
    chain_id: BigUint,
    raw_update_schedule: String,
    whitelisted_reward_tokens: Arc<Vec<WhitelistedRewardToken>>,
    multicall_contract: Arc<Mutex<MulticallContract>>,
    metrom_contract: Arc<MetromContract>,
    defillama_client: Arc<DefiLlamaClient>,
) -> Result<(), StartChainWatcherError> {
    let update_schedule = raw_update_schedule
        .parse::<Schedule>()
        .map_err(StartChainWatcherError::UpdateSchedule)?;

    tracing::info!(
        "Starting chain whitelisted reward tokens updater for chain id {}",
        chain_id
    );
    tasks::update_whitelisted_reward_tokens(
        multicall_contract,
        metrom_contract,
        update_schedule,
        whitelisted_reward_tokens,
        defillama_client,
    )
    .await;

    Ok(())
}

async fn start_chain_tasks<D: MetromDb, S: S3, DM: DataManager, A: AmmSubgraphOps>(
    db: D,
    s3: Arc<S>,
    data_manager_client: Arc<DM>,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
    defillama_client: Arc<DefiLlamaClient>,
    configs: HashMap<BigUint, ChainConfig>,
) {
    let mut join_set = JoinSet::new();
    for (chain_id, chain_config) in configs.into_iter() {
        let metrom_contract = unwrap_or_exit_with_message!(
            get_metrom_contract(
                &chain_id,
                chain_config.rpc_url.clone(),
                chain_config.updater_private_key.clone(),
                chain_config.metrom_contract_address.clone(),
            )
            .await
            .map(Arc::new),
            |err| tracing::error!(error = ?err, "Could not setup Metrom contract")
        );

        let multicall_contract = unwrap_or_exit_with_message!(
            get_multicall_contract(
                &chain_id,
                chain_config.rpc_url.clone(),
                chain_config.whitelisted_rewards.multicall_address
            )
            .await
            .map(Mutex::new)
            .map(Arc::new),
            |err| tracing::error!(error = ?err, "Could not setup Metrom contract")
        );

        join_set.spawn(start_chain_campaigns_updater(
            db.clone(),
            s3.clone(),
            data_manager_client.clone(),
            chain_id.clone(),
            chain_config.clone(),
            metrom_contract.clone(),
            amm_subgraph_clients.clone(),
        ));
        join_set.spawn(start_chain_whitelisted_reward_tokens_updater(
            chain_id,
            chain_config.whitelisted_rewards.update_schedule,
            Arc::new(chain_config.whitelisted_rewards.tokens.clone()),
            multicall_contract,
            metrom_contract,
            defillama_client.clone(),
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
        |err| tracing::error!(error = ?err, "Could not read config")
    );
    let amm_subgraph_clients = unwrap_or_exit_with_message!(
        get_amm_subgraph_clients(&config),
        |err| tracing::error!(error = ?err, "Could not get AMM subgraph clients")
    );
    let data_manager_client = unwrap_or_exit_with_message!(
        DataManagerClient::new(config.data_manager.endpoint, config.data_manager.jwt)
            .await
            .map(Arc::new),
        |err| tracing::error!(error = ?err, "Could not get data manager client")
    );
    let db = unwrap_or_exit_with_message!(
        Db::connect(&config.db).await,
        |err| tracing::error!(error = ?err, "Could not get database connection pool")
    );
    let s3 = Arc::new(S3Client::new(config.s3));
    let defillama_client = unwrap_or_exit_with_message!(
        DefiLlamaClient::new().map(Arc::new),
        |err| tracing::error!(error = ?err,"Could not build DefiLlama client")
    );
    start_chain_tasks(
        db,
        s3,
        data_manager_client,
        amm_subgraph_clients,
        defillama_client,
        config.chain_configs,
    )
    .await;
}
