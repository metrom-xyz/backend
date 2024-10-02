pub mod data_manager;
pub mod db;
pub mod s3;
pub mod specification;
pub mod subgraph;
pub mod tasks;
pub mod tx_manager;
pub mod types;

pub mod contract {
    use alloy::sol;

    sol! {
        #[sol(rpc)]
        contract Multicall3 {
            struct Call3 {
                address target;
                bool allowFailure;
                bytes callData;
            }

            struct Result {
                bool success;
                bytes returnData;
            }

            function aggregate3(Call3[] calldata calls) external view returns (Result[] memory returnData);
        }
    }

    sol! {
        #[sol(rpc)]
        contract Metrom {
            struct DistributeRewardsBundle {
                bytes32 campaignId;
                bytes32 root;
                bytes32 data;
            }

            struct SetMinimumRewardTokenRateBundle {
                address token;
                uint256 minimumRate;
            }

            function minimumRewardTokenRate(address token) external view returns (uint256 minimumRate);

            function distributeRewards(DistributeRewardsBundle[] calldata bundles) external;

            function setMinimumRewardTokenRates(SetMinimumRewardTokenRateBundle[] calldata bundles) external;
        }
    }
}

use std::{collections::HashMap, env, fs::File, path::PathBuf, sync::Arc};

use alloy::{
    network::{Ethereum, EthereumWallet, NetworkWallet},
    providers::{
        fillers::{ChainIdFiller, GasFiller},
        ProviderBuilder,
    },
    signers::local::PrivateKeySigner,
};
use futures::stream::{FuturesUnordered, StreamExt};
use futures::FutureExt;
use metrom_commons::{
    clients::{defillama::DefiLlamaClient, get_retryable_http_rpc_client},
    cron_scheduler::CronScheduler,
    traits::ToPrimitive,
    types::{BigUint, Token},
};
use tasks::{
    SnapshotCampaignsParams, UpdateCampaignsParams, UpdateWhitelistedRewardTokenRatesParams,
};
use tokio::sync::Mutex;
use tracing_subscriber::{filter::LevelFilter, EnvFilter, FmtSubscriber};
use tx_manager::TransactionsManager;

use crate::{
    contract::{Metrom, Multicall3},
    types::Config,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{
    data_manager::DataManagerClient,
    db::Db,
    s3::S3Client,
    subgraph::{AmmSubgraphClient, BlocksSubgraphClient, MetromSubgraphClient},
};

fn setup_tracing() {
    let tracing_env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env()
        .expect("Could not setup tracing env filter: {err:?}");

    let subscriber = FmtSubscriber::builder()
        .json()
        .with_target(false)
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(true)
        .finish();

    tracing::subscriber::set_global_default(subscriber)
        .expect("Could not setup global subscriber for tracing purposes");
}

async fn get_config() -> Config {
    let path = if let Ok(alt_config_path) = env::var("CONFIG_PATH") {
        let mut path = PathBuf::new();
        path.push(alt_config_path);
        path
    } else {
        directories::ProjectDirs::from("xyz", "metrom", "backend")
            .map(|dirs| PathBuf::from(dirs.config_dir()))
            .expect("Could not get base project directory")
    };

    let path = path
        .to_str()
        .expect("Could not convert config path to string");

    let file =
        File::open(path).unwrap_or_else(|_| panic!("Could not open config file at path {path}"));

    serde_yaml::from_reader(file)
        .unwrap_or_else(|err| panic!("Could not deserialize config file at path {path}: {err:?}",))
}

fn get_amm_subgraph_clients(
    chain_id: BigUint,
    config: HashMap<String, String>,
) -> HashMap<String, Arc<AmmSubgraphClient>> {
    let mut amm_subgraph_clients = HashMap::with_capacity(config.len());

    for (amm, url) in config.into_iter() {
        let client = AmmSubgraphClient::new(chain_id.clone(), url.clone())
            .map(Arc::new)
            .unwrap_or_else(|_| {
                panic!("Could not build AMM subgraph client for {amm} with URL {url}")
            });
        amm_subgraph_clients.insert(amm, client);
    }

    amm_subgraph_clients
}

pub async fn start() {
    setup_tracing();

    let config = get_config().await;

    let amm_subgraph_clients = Arc::new(get_amm_subgraph_clients(
        config.metronome.chain_id.clone(),
        config.metronome.subgraphs.amms,
    ));

    let data_manager_client =
        DataManagerClient::new(config.data_manager.endpoint, config.data_manager.jwt)
            .await
            .map(Arc::new)
            .expect("Could not get data manager client");

    let db = Db::connect(&config.db)
        .await
        .expect("Could not get database connection pool");

    let s3 = Arc::new(S3Client::new(config.s3));

    let defillama_client = DefiLlamaClient::new()
        .map(Arc::new)
        .expect("Could not build DefiLlama client");

    let rpc_client = get_retryable_http_rpc_client(config.metronome.rpc_url.clone())
        .unwrap_or_else(|err| panic!("Could not build retryable RPC HTTP client: {err:?}"));
    let rpc_provider = ProviderBuilder::new().on_client(rpc_client);

    let metrom_contract = Arc::new(Metrom::new(
        config.metronome.metrom_contract_address.unwrap(),
        rpc_provider.clone(),
    ));

    let multicall_contract = Arc::new(Multicall3::new(
        config
            .metronome
            .whitelisted_rewards
            .multicall_address
            .unwrap(),
        rpc_provider.clone(),
    ));

    let rpc_client = get_retryable_http_rpc_client(config.metronome.rpc_url)
        .unwrap_or_else(|err| panic!("Could not build retryable RPC client: {err:?}"));
    let updater_provider = ProviderBuilder::new()
        .filler(GasFiller)
        .filler(ChainIdFiller::new(Some(
            config.metronome.chain_id.to_u64().unwrap_or_else(|| {
                panic!(
                    "Could not convert chain id {} to u64",
                    config.metronome.chain_id
                )
            }),
        )))
        .on_client(rpc_client);

    let updater_wallet = config
        .metronome
        .transactions_manager
        .updater_private_key
        .parse::<PrivateKeySigner>()
        .map(EthereumWallet::new)
        .expect("Could not build updater signer");
    tracing::info!(
        "Submitting update transactions from address {}",
        NetworkWallet::<Ethereum>::default_signer_address(&updater_wallet)
    );

    let blocks_subgraph_client = BlocksSubgraphClient::new(config.metronome.subgraphs.blocks)
        .map(Arc::new)
        .expect("Could not build blocks subgraph client");

    let metrom_subgraph_client = MetromSubgraphClient::new(config.metronome.subgraphs.metrom)
        .map(Arc::new)
        .expect("Could not build Metrom subgraph client");

    db.save_whitelisted_reward_tokens(
        config
            .metronome
            .whitelisted_rewards
            .tokens
            .iter()
            .map(|token| Token {
                chain_id: config.metronome.chain_id.clone(),
                address: token.address,
                symbol: token.symbol.clone(),
                name: token.name.clone(),
                decimals: BigUint::from(token.decimals as i64),
            })
            .collect(),
    )
    .await
    .expect("Could not save whitelisted reward tokens to database");

    let mut tasks = FuturesUnordered::new();

    let tx_manager = Arc::new(TransactionsManager::new(
        config.metronome.chain_id.clone(),
        db.clone(),
        updater_provider,
        updater_wallet,
        metrom_contract.clone(),
        config
            .metronome
            .transactions_manager
            .force_legacy
            .unwrap_or(false),
        config
            .metronome
            .transactions_manager
            .max_campaign_updates_per_transaction,
        config
            .metronome
            .transactions_manager
            .min_resubmission_time_seconds,
        config.metronome.transactions_manager.min_confirmations,
    ));
    tasks.push(
        tx_manager
            .clone()
            .start_background_checker(config.metronome.transactions_manager.refresh_schedule)
            .expect("Could not start tx manager background checker"),
    );

    let snapshot_campaigns_task = CronScheduler::new(
        config.metronome.snapshot_schedule,
        Arc::new(SnapshotCampaignsParams {
            chain_id: config.metronome.chain_id.clone(),
            db: db.clone(),
            data_manager_client: data_manager_client.clone(),
            tx_manager: tx_manager.clone(),
        }),
        |execution_time, params| {
            async move {
                if let Err(err) =
                    tasks::snapshot_campaigns(execution_time.naive_utc(), params).await
                {
                    tracing::error!(
                        "An error occurred while executing a campaigns snapshotting task: {err:?}"
                    )
                }
            }
            .boxed()
        },
    )
    .map(Mutex::new)
    .map(Arc::new)
    .expect("Could not setup cron-scheduled campaigns snapshotting task");

    tasks.push(
        CronScheduler::start(
            config.metronome.update_schedule,
            UpdateCampaignsParams {
                chain_id: config.metronome.chain_id.clone(),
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
        ).expect("Could not start campaigns update task")
    );

    tasks.push(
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
        }).expect("Could not start campaigns update task")
    );

    while let Some(res) = tasks.next().await {
        tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
    }
}
