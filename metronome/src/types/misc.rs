use std::sync::Arc;

use chrono::NaiveDateTime;
use ethers::{
    contract::Multicall,
    middleware::SignerMiddleware,
    providers::{Http, Provider},
    signers::LocalWallet,
};
use metrom_commons::types::{
    Address, BigInt, BigUint, BlacklistedAccount, Bytes, Bytes32, Campaign, Pool, Reward,
    WhitelistedAccount,
};

use crate::contracts::metrom::Metrom;

pub type Signer = SignerMiddleware<Arc<Provider<Http>>, LocalWallet>;
pub type MetromContract = Metrom<Provider<Http>>;
pub type MulticallContract = Multicall<Provider<Http>>;

#[derive(Clone, Debug)]
pub struct LightBlock {
    pub number: BigUint,
    pub timestamp: NaiveDateTime,
}

#[derive(Clone, Debug)]
pub struct IndexedSubgraphReward {
    pub token: Address,
    pub amount: BigUint,
}

#[derive(Clone, Debug)]
pub struct IndexedSubgraphCampaign {
    pub id: Bytes32,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub specification: Bytes32,
    pub pool_address: Address,
    pub rewards: Vec<IndexedSubgraphReward>,
}

#[derive(Clone, Debug)]
pub struct IndexedCampaign {
    pub campaign: Campaign,
    pub pool: Pool,
    pub rewards: Vec<Reward>,
    pub whitelisted_accounts: Vec<WhitelistedAccount>,
    pub blacklisted_accounts: Vec<BlacklistedAccount>,
}

pub struct PositionUpdate {
    pub id: Bytes,
    pub owner: Address,
    pub lower_tick: BigInt,
    pub upper_tick: BigInt,
    pub direct: bool,
    pub delta: BigInt,
}

pub struct TickUpdate {
    pub new_tick: BigInt,
}

pub enum PoolUpdatePayload {
    Position(PositionUpdate),
    Tick(TickUpdate),
}

pub struct PoolUpdate {
    pub timestamp: NaiveDateTime,
    pub payload: PoolUpdatePayload,
}
