use chrono::NaiveDateTime;
use ethers::{
    middleware::SignerMiddleware,
    providers::{Http, Provider},
    signers::LocalWallet,
};

use crate::contracts::metrom_campaigns_batch_updater::MetromCampaignsBatchUpdater;

use super::{Address, BigInt, BigUint};
pub type Signer = SignerMiddleware<Provider<Http>, LocalWallet>;
pub type UpdaterContract = MetromCampaignsBatchUpdater<Signer>;

#[derive(Clone)]
pub struct BlockNumberAndTime {
    pub number: BigUint,
    pub time: NaiveDateTime,
}

pub struct PositionUpdate {
    pub block_number: BigUint,
    pub subgraph_id: Vec<u8>,
    pub owner: Address,
    pub lower_tick: BigInt,
    pub upper_tick: BigInt,
    pub direct: bool,
    pub delta: BigInt,
}

pub struct TickUpdate {
    pub block_number: BigUint,
    pub new_tick: BigInt,
}

pub enum PoolUpdate {
    Position(PositionUpdate),
    Tick(TickUpdate),
}
