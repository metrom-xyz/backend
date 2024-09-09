use alloy::{
    network::Ethereum,
    providers::{
        fillers::{ChainIdFiller, FillProvider, GasFiller, JoinFill},
        Identity, ReqwestProvider,
    },
    transports::http::ReqwestTransport,
};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    Address, BigInt, BigUint, Blacklist, Bytes, Bytes32, Campaign, Reward, Whitelist,
};

use crate::contract::{Metrom::MetromInstance, Multicall3::Multicall3Instance};

pub type MetromUpdaterProvider = FillProvider<
    JoinFill<JoinFill<Identity, GasFiller>, ChainIdFiller>,
    ReqwestProvider,
    ReqwestTransport,
    Ethereum,
>;
pub type MetromContract = MetromInstance<ReqwestTransport, ReqwestProvider, Ethereum>;
pub type Multicall3Contract = Multicall3Instance<ReqwestTransport, ReqwestProvider, Ethereum>;

#[derive(Clone, Debug)]
pub struct IndexedSubgraphReward {
    pub token: Address,
    pub amount: BigUint,
}

#[derive(Clone, Debug)]
pub struct IndexedSubgraphCampaign {
    pub id: Bytes32,
    pub created_at: NaiveDateTime,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub specification: Bytes32,
    pub pool_address: Address,
    pub rewards: Vec<IndexedSubgraphReward>,
}

#[derive(Clone, Debug)]
pub struct IndexedCampaign {
    pub campaign: Campaign,
    pub rewards: Vec<Reward>,
    pub whitelist: Option<Whitelist>,
    pub blacklist: Option<Blacklist>,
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
