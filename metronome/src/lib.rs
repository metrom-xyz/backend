pub mod cron_scheduler;
pub mod data_manager;
pub mod db;
pub mod s3;
pub mod subgraph;
pub mod tasks;
pub mod tx_manager;
pub mod types;

pub mod contract {
    use ethers::contract::abigen;

    abigen!(Metrom, "./abis/Metrom.json");
}

use std::{collections::HashMap, env, fs::File, path::PathBuf, sync::Arc};

use cron_scheduler::CronScheduler;
use ethers::{
    contract::{Multicall, MulticallVersion},
    middleware::MiddlewareBuilder,
    providers::{Http, Provider},
    signers::{LocalWallet, Signer},
};
use futures::stream::{FuturesUnordered, StreamExt};
use futures::FutureExt;
use metrom_commons::{clients::defillama::DefiLlamaClient, traits::ToPrimitive};
use tasks::{
    SnapshotCampaignsParams, UpdateCampaignsParams, UpdateWhitelistedRewardTokenRatesParams,
};
use tokio::sync::Mutex;
use tracing_subscriber::{filter::LevelFilter, EnvFilter, FmtSubscriber};
use tx_manager::TxManager;

use crate::{contract::metrom::Metrom, types::Config};

#[cfg_attr(test, mockall_double::double)]
use crate::{
    data_manager::DataManagerClient,
    db::Db,
    s3::S3Client,
    subgraph::{AmmSubgraphClient, BlocksSubgraphClient, MetromSubgraphClient},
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
    let path = if let Ok(alt_config_path) = env::var("CONFIG_PATH") {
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

    let rpc_provider = unwrap_res_or_exit_with_message!(
        Provider::<Http>::try_from(config.metronome.rpc_url.clone()).map(Arc::new),
        |err| tracing::error!(
            "Could not build RPC provider from RPC URL {} :{:?}",
            config.metronome.rpc_url,
            err
        )
    );

    let metrom_contract = Arc::new(Metrom::new(
        config.metronome.metrom_contract_address.unwrap(),
        rpc_provider.clone(),
    ));

    let multicall_contract = unwrap_res_or_exit_with_message!(
        Multicall::new(
            rpc_provider.clone(),
            Some(
                config
                    .metronome
                    .whitelisted_rewards
                    .multicall_address
                    .unwrap()
            )
        )
        .await
        .map(|multicall| Arc::new(Mutex::new(multicall.version(MulticallVersion::Multicall3)))),
        |err| tracing::error!("Could not build multicall: {err:?}")
    );

    let updater_client = unwrap_res_or_exit_with_message!(
        config
            .metronome
            .tx_manager
            .updater_private_key
            .parse::<LocalWallet>()
            .map(|wallet| {
                let wallet = wallet.with_chain_id(config.metronome.chain_id.to_u64().unwrap());
                rpc_provider.clone().with_signer(wallet)
            }),
        |err| tracing::error!("Could not build updater signer: {err:?}")
    );
    tracing::info!(
        "Submitting update transactions from address 0x{:x}",
        updater_client.address()
    );

    let blocks_subgraph_client = unwrap_res_or_exit_with_message!(
        BlocksSubgraphClient::new(config.metronome.subgraphs.blocks).map(Arc::new),
        |err| tracing::error!("Could not build blocks subgraph client: {err:?}")
    );

    let metrom_subgraph_client = unwrap_res_or_exit_with_message!(
        MetromSubgraphClient::new(config.metronome.subgraphs.metrom).map(Arc::new),
        |err| tracing::error!("Could not build Metrom subgraph client: {err:?}")
    );

    let mut tasks = FuturesUnordered::new();

    let tx_manager = Arc::new(TxManager::new(
        db.clone(),
        updater_client,
        metrom_contract.clone(),
        config.metronome.tx_manager.max_campaign_updates_per_tx,
        config.metronome.tx_manager.min_resubmission_time_seconds,
    ));
    tasks.push(unwrap_res_or_exit_with_message!(
        tx_manager
            .clone()
            .start_background_checker(config.metronome.tx_manager.refresh_schedule),
        |err| tracing::error!("Could not start tx manager background checker: {err:?}")
    ));

    let snapshot_campaigns_task = unwrap_res_or_exit_with_message!(
        CronScheduler::new(
            config.metronome.snapshot_schedule,
            Arc::new(SnapshotCampaignsParams {
                db: db.clone(),
                data_manager_client: data_manager_client.clone(),
                tx_manager: tx_manager.clone(),
            }),
            |execution_time, params| {
                async move {
                    if let Err(err) = tasks::snapshot_campaigns(execution_time.naive_utc(), params).await {
                        tracing::error!(
                            "An error occurred while executing a campaigns snapshotting task: {err:?}"
                        )
                    }
                }
                .boxed()
            }
        ).map(Mutex::new).map(Arc::new),
        |err| tracing::error!(
            "Could not setup cron-scheduled campaigns snapshotting task: {err:?}"
        )
    );

    tasks.push(unwrap_res_or_exit_with_message!(
        CronScheduler::start(
            config.metronome.update_schedule,
            UpdateCampaignsParams {
                db: db.clone(),
                s3: s3.clone(),
                data_manager_client: data_manager_client.clone(),
                reorg_offset: config.metronome.reorg_offset,
                blocks_subgraph_client: blocks_subgraph_client.clone(),
                metrom_subgraph_client: metrom_subgraph_client.clone(),
                amm_subgraph_clients: amm_subgraph_clients.clone(),
            },
            move |_, params| {
                let snapshot_campaigns_task = snapshot_campaigns_task.clone();
                async move {
                    tasks::update_campaigns(params).await;
                    if let Err(err) = snapshot_campaigns_task.lock().await.run_if_allowed().await {
                        tracing::error!(
                            "An error occurred while running the campaigns snapshotting task if allowed by the cron expression: {err:?}"
                        )
                    }
                }
                .boxed()
            }
        ),
        |err| tracing::error!("Could not start campaigns update task: {err:?}")
    ));

    tasks.push(unwrap_res_or_exit_with_message!(
        CronScheduler::start(
            config.metronome.whitelisted_rewards.update_schedule,
            UpdateWhitelistedRewardTokenRatesParams {
                multicall_contract,
                metrom_contract: metrom_contract.clone(),
                tx_manager: tx_manager.clone(),
                whitelisted_reward_tokens: Arc::new(config.metronome.whitelisted_rewards.tokens),
                defillama_client,
            },
            |_, params| {
            async move {
                if let Err(err) = tasks::update_whitelisted_reward_token_rates(
                    params,
                )
                .await
                {
                    tracing::error!(
                        "An error occurred while executing a whitelisted reward token rates update task: {err:?}"
                    )
                }
            }
            .boxed()
        }),
        |err| tracing::error!("Could not start campaigns update task: {err:?}")
    ));

    while let Some(res) = tasks.next().await {
        tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
    }
}
