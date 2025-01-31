use alloy::{
    network::Ethereum,
    primitives::{Address, Bytes, I256, U256},
    providers::{
        fillers::{ChainIdFiller, FillProvider, JoinFill},
        Identity,
    },
};
use chrono::NaiveDateTime;
use metrom_commons::{
    clients::{RetryableReqwestProvider, RetryableReqwestTransport},
    types::amm::Amm,
};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct DataManagerConfig {
    pub endpoint: String,
    pub jwt: String,
}

#[derive(Deserialize)]
pub struct S3Config {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
}

#[derive(Deserialize)]
pub struct TransactionsManagerConfig {
    pub force_legacy: Option<bool>,
    pub refresh_schedule: String,
    pub min_resubmission_time_seconds: i64,
    pub max_campaign_updates_per_transaction: usize,
    pub min_confirmations: u64,
    pub updater_private_key: String,
}

#[derive(Deserialize)]
pub struct SubgraphsConfig {
    pub blocks: String,
    pub metrom: String,
}

#[derive(Deserialize)]
pub struct WhitelistedToken {
    pub address: Address,
    pub decimals: u32,
    pub minimum_update_percentage_change: f64,
    pub desired_usd_hourly_rate: f64,
}

#[derive(Deserialize)]
pub struct AmmConfig {
    pub amm: Amm,
    pub subgraph_url: String,
    pub staking_contracts: Vec<Address>,
}

#[derive(Deserialize)]
pub struct RatesUpdaterConfig {
    pub update_schedule: String,
    pub multicall_address: Address,
    pub rewards: Vec<WhitelistedToken>,
    pub fees: Vec<WhitelistedToken>,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub data_manager: DataManagerConfig,
    pub s3: S3Config,
    pub resolver_endpoint: String,
    pub chain_id: i32,
    pub measurements_schedule: String,
    pub update_schedule: String,
    pub snapshot_schedule: String,
    pub reorg_offset: i32,
    pub rpc_url: String,
    pub metrom_contract_address: Address,
    pub transactions_manager: TransactionsManagerConfig,
    pub subgraphs: SubgraphsConfig,
    pub dexes: HashMap<String, Vec<AmmConfig>>,
    pub liquity_v2s: HashMap<String, String>,
    pub rates_updater: RatesUpdaterConfig,
}

pub type MetromUpdaterProvider = FillProvider<
    JoinFill<Identity, ChainIdFiller>,
    RetryableReqwestProvider,
    RetryableReqwestTransport,
    Ethereum,
>;

pub enum ConcentratedAmmPoolUpdatePayload {
    Liquidity {
        position_id: Bytes,
        owner: Address,
        lower_tick: I256,
        upper_tick: I256,
        direct: bool,
        delta: I256,
    },
    Transfer {
        position_id: Bytes,
        to: Address,
    },
    Tick(I256),
}

pub enum StableSwapAmmPoolUpdatePayload {
    Liquidity {
        owner: Address,
        delta: I256,
    },
    Transfer {
        from: Address,
        to: Address,
        amount: U256,
    },
}

pub enum AmmPoolUpdatePayload {
    Concentrated(ConcentratedAmmPoolUpdatePayload),
    StableSwap(StableSwapAmmPoolUpdatePayload),
}

pub struct AmmPoolUpdate {
    pub timestamp: NaiveDateTime,
    pub payload: AmmPoolUpdatePayload,
}

pub enum LiquityV2MintedDebtUpdatePayload {
    DebtChange { owner: Address, delta: I256 },
    TroveTransfer { to: Address },
}

pub struct LiquityV2MintedDebtUpdate {
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub payload: LiquityV2MintedDebtUpdatePayload,
}

pub enum LiquityV2CollateralUpdatePayload {
    CollateralChange {
        owner: Address,
        collateral: Address,
        delta: I256,
    },
    TroveTransfer {
        to: Address,
    },
}

pub struct LiquityV2CollateralUpdate {
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub payload: LiquityV2CollateralUpdatePayload,
}

pub struct LiquityV2StabilityPoolUpdate {
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub owner: Address,
    pub delta: I256,
}
