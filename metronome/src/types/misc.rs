use alloy::{
    network::Ethereum,
    primitives::{Address, Bytes, B256, I256, U256},
    providers::{
        fillers::{ChainIdFiller, FillProvider, GasFiller, JoinFill},
        Identity,
    },
};
use chrono::NaiveDateTime;
use metrom_commons::clients::{RetryableReqwestProvider, RetryableReqwestTransport};

pub type MetromUpdaterProvider = FillProvider<
    JoinFill<JoinFill<Identity, GasFiller>, ChainIdFiller>,
    RetryableReqwestProvider,
    RetryableReqwestTransport,
    Ethereum,
>;

#[derive(Clone, Debug)]
pub struct IndexedSubgraphReward {
    pub token: Address,
    pub amount: U256,
}

#[derive(Clone, Debug)]
pub struct IndexedSubgraphCampaign {
    pub id: B256,
    pub created_at: NaiveDateTime,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub specification: B256,
    pub pool_address: Address,
    pub rewards: Vec<IndexedSubgraphReward>,
}

pub struct PositionUpdate {
    pub id: Bytes,
    pub owner: Address,
    pub lower_tick: I256,
    pub upper_tick: I256,
    pub direct: bool,
    pub delta: I256,
}

pub struct TickUpdate {
    pub new_tick: I256,
}

pub enum PoolUpdatePayload {
    Position(PositionUpdate),
    Tick(TickUpdate),
}

pub struct PoolUpdate {
    pub timestamp: NaiveDateTime,
    pub payload: PoolUpdatePayload,
}
