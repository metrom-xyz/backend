use alloy::{
    network::Ethereum,
    providers::{
        fillers::{ChainIdFiller, FillProvider, GasFiller, JoinFill},
        Identity,
    },
};
use chrono::NaiveDateTime;
use metrom_commons::{
    clients::{RetryableReqwestProvider, RetryableReqwestTransport},
    types::{Address, BigInt, BigUint, Bytes, Bytes32, Campaign, Reward, Specification},
};

use crate::contract::{Metrom::MetromInstance, Multicall3::Multicall3Instance};

pub type MetromUpdaterProvider = FillProvider<
    JoinFill<JoinFill<Identity, GasFiller>, ChainIdFiller>,
    RetryableReqwestProvider,
    RetryableReqwestTransport,
    Ethereum,
>;
pub type MetromContract =
    MetromInstance<RetryableReqwestTransport, RetryableReqwestProvider, Ethereum>;
pub type Multicall3Contract =
    Multicall3Instance<RetryableReqwestTransport, RetryableReqwestProvider, Ethereum>;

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
    pub specification: Option<Specification>,
    pub rewards: Vec<Reward>,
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
