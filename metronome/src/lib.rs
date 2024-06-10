pub mod constants;
pub mod contracts;
pub mod data_manager;
pub mod db;
pub mod s3;
pub mod subgraph;
pub mod tasks;
pub mod types;
pub mod utils;

use std::{collections::HashMap, env, fs::File, path::PathBuf, sync::Arc};

use cron::Schedule;
use data_manager::DataManagerClient;
use ethers::{
    contract::{Multicall, MulticallVersion},
    middleware::SignerMiddleware,
    providers::{Http, Provider},
    signers::{LocalWallet, Signer as EthersSigner},
};
use metrom_commons::{
    clients::defillama::DefiLlamaClient,
    types::{Address, BigUint},
};
use num_traits::ToPrimitive;
use s3::S3Client;
use tokio::{sync::Mutex, task::JoinSet};
use tracing_futures::Instrument;
use tracing_subscriber::{filter::LevelFilter, EnvFilter, FmtSubscriber};
use types::MulticallContract;

use crate::{
    contracts::metrom::Metrom,
    db::Db,
    subgraph::{AmmSubgraphClient, BlocksSubgraphClient, MetromSubgraphClient},
    types::{Config, MetromContract},
};

macro_rules! unwrap_res_or_exit_with_message {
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

macro_rules! unwrap_opt_or_exit_with_message {
    ($res:expr, $before_exit:expr) => {{
        let result = $res;
        if let None = result {
            $before_exit;
            std::process::exit(1);
        } else {
            result.unwrap()
        }
    }};
}

fn setup_tracing() {
    let tracing_env_filter = unwrap_res_or_exit_with_message!(
        EnvFilter::builder()
            .with_default_directive(LevelFilter::INFO.into())
            .from_env(),
        |err| println!("Could not setup tracing env filter: {err:?}")
    );

    let subscriber = FmtSubscriber::builder()
        .json()
        .with_target(false)
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(true)
        .finish();

    unwrap_res_or_exit_with_message!(
        tracing::subscriber::set_global_default(subscriber),
        |err| println!("Could not setup global subscriber for tracing purposes: {err:?}")
    )
}

async fn get_config() -> Config {
    let path = if let Some(alt_config_path) = env::var("CONFIG_PATH").ok() {
        let mut path = PathBuf::new();
        path.push(alt_config_path);
        path
    } else {
        unwrap_opt_or_exit_with_message!(
            directories::ProjectDirs::from("xyz", "metrom", "backend")
                .map(|dirs| PathBuf::from(dirs.config_dir())),
            tracing::error!("Could not get base project directory")
        )
    };

    let path = unwrap_opt_or_exit_with_message!(
        path.to_str(),
        tracing::error!("Could not convert config path to string")
    );

    tracing::info!("Reading config at path {}", path);
    let file = unwrap_res_or_exit_with_message!(File::open(path), |err| tracing::error!(
        "Could not open config file at path {}: {:?}",
        path,
        err
    ));

    unwrap_res_or_exit_with_message!(serde_yaml::from_reader(file), |err| tracing::error!(
        "Could not deserialize config file at path {}: {:?}",
        path,
        err
    ))
}

fn get_amm_subgraph_clients(
    config: HashMap<String, String>,
) -> HashMap<String, Arc<AmmSubgraphClient>> {
    let mut amm_subgraph_clients = HashMap::with_capacity(config.len());

    tracing::info!("Getting AMM subgraph clients");
    for (amm, url) in config.into_iter() {
        let client = unwrap_res_or_exit_with_message!(
            AmmSubgraphClient::new(url.clone()).map(Arc::new),
            |err| tracing::error!(
                "Could not build AMM subgraph client for {} with URL {}: {:?}",
                amm,
                url,
                err
            )
        );
        amm_subgraph_clients.insert(amm, client);
    }

    amm_subgraph_clients
}

async fn get_metrom_contract(
    chain_id: &BigUint,
    rpc_url: String,
    updater_pk: String,
    address: Address,
) -> MetromContract {
    tracing::info!("Getting Metrom contract");

    let updater_wallet = unwrap_res_or_exit_with_message!(
        updater_pk
            .parse::<LocalWallet>()
            .map(|pk| pk.with_chain_id(chain_id.to_u64().unwrap())),
        |err| tracing::error!("Could not parse updater private key: {:?}", err)
    );

    let provider = unwrap_res_or_exit_with_message!(
        Provider::<Http>::try_from(rpc_url.clone()),
        |err| tracing::error!(
            "Could not build RPC provider from RPC URL {} :{:?}",
            rpc_url,
            err
        )
    );

    Metrom::new(
        address.unwrap(),
        Arc::new(SignerMiddleware::new(provider, updater_wallet)),
    )
}

async fn get_multicall_contract(
    chain_id: &BigUint,
    rpc_url: String,
    address: Address,
) -> MulticallContract {
    tracing::info!("Getting multicall contract");

    // we use a random pk because we need a signer for typing reasons even though
    // we don't actually want to post anything on-chain through the multicall contract
    let wallet = unwrap_res_or_exit_with_message!(
        "0000000000000000000000000000000000000000000000000000000000000001"
            .parse::<LocalWallet>()
            .map(|pk| pk.with_chain_id(chain_id.to_u64().unwrap())),
        |err| tracing::error!("Could not parse random private key: {:?}", err)
    );

    let provider = unwrap_res_or_exit_with_message!(
        Provider::<Http>::try_from(rpc_url.clone()),
        |err| tracing::error!(
            "Could not build RPC provider from RPC URL {} :{:?}",
            rpc_url,
            err
        )
    );

    unwrap_res_or_exit_with_message!(
        Multicall::new(
            Arc::new(SignerMiddleware::new(provider, wallet)),
            Some(address.unwrap())
        )
        .await
        .map(|multicall| multicall.version(MulticallVersion::Multicall3)),
        |err| tracing::error!("Could not build multicall: {:?}", err)
    )
}

pub async fn start() {
    setup_tracing();

    let config = get_config().await;

    let amm_subgraph_clients = Arc::new(get_amm_subgraph_clients(config.metronome.subgraphs.amms));

    let data_manager_client = unwrap_res_or_exit_with_message!(
        DataManagerClient::new(config.data_manager.endpoint, config.data_manager.jwt)
            .await
            .map(Arc::new),
        |err| tracing::error!(error = ?err, "Could not get data manager client")
    );

    let db = unwrap_res_or_exit_with_message!(
        Db::connect(&config.db).await,
        |err| tracing::error!(error = ?err, "Could not get database connection pool")
    );

    let s3 = Arc::new(S3Client::new(config.s3));

    let defillama_client = unwrap_res_or_exit_with_message!(
        DefiLlamaClient::new().map(Arc::new),
        |err| tracing::error!(error = ?err,"Could not build DefiLlama client")
    );

    let metrom_contract = Arc::new(
        get_metrom_contract(
            &config.metronome.chain_id,
            config.metronome.rpc_url.clone(),
            config.metronome.updater_private_key.clone(),
            config.metronome.metrom_contract_address.clone(),
        )
        .await,
    );

    let multicall_contract = Arc::new(Mutex::new(
        get_multicall_contract(
            &config.metronome.chain_id,
            config.metronome.rpc_url.clone(),
            config.metronome.whitelisted_rewards.multicall_address,
        )
        .await,
    ));

    let blocks_subgraph_client = unwrap_res_or_exit_with_message!(
        BlocksSubgraphClient::new(config.metronome.subgraphs.blocks).map(Arc::new),
        |err| tracing::error!(error = ?err, "Could not build blocks subgraph client")
    );

    let metrom_subgraph_client = unwrap_res_or_exit_with_message!(
        MetromSubgraphClient::new(config.metronome.subgraphs.metrom).map(Arc::new),
        |err| tracing::error!(error = ?err, "Could not build Metrom subgraph client")
    );

    let campaigns_update_schedule = unwrap_res_or_exit_with_message!(
        config.metronome.update_schedule.parse::<Schedule>(),
        |err| tracing::error!(error = ?err, "Could not parse campaigns update schedule cron expression")
    );

    let campaigns_snapshot_schedule = unwrap_res_or_exit_with_message!(
        config.metronome.snapshot_schedule.parse::<Schedule>(),
        |err| tracing::error!(error = ?err, "Could not parse campaigns snapshot schedule cron expression")
    );

    let whitelisted_reward_token_rates_update_schedule = unwrap_res_or_exit_with_message!(
        config
            .metronome
            .whitelisted_rewards
            .update_schedule
            .parse::<Schedule>(),
        |err| tracing::error!(error = ?err, "Could not parse whitelisted reward token rates update schedule cron expression")
    );

    let mut join_set = JoinSet::new();

    join_set.spawn(
        tasks::update_campaigns(
            db.clone(),
            s3.clone(),
            data_manager_client.clone(),
            metrom_contract.clone(),
            campaigns_update_schedule,
            campaigns_snapshot_schedule,
            config.metronome.reorg_offset,
            blocks_subgraph_client,
            metrom_subgraph_client,
            amm_subgraph_clients,
        )
        .in_current_span(),
    );

    join_set.spawn(
        tasks::update_whitelisted_reward_tokens(
            multicall_contract,
            metrom_contract,
            whitelisted_reward_token_rates_update_schedule,
            Arc::new(config.metronome.whitelisted_rewards.tokens),
            defillama_client,
        )
        .in_current_span(),
    );

    while let Some(res) = join_set.join_next().await {
        tracing::error!(
            result = ?res,
            "The chain watcher task unexpectedly stopped, address immediately"
        );
    }
}
